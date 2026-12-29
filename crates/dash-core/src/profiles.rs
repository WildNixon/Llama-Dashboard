//! Adding, renaming and deleting profiles from the page.
use crate::{
    App, No,
    app::Act,
    live::Active,
    projects::{Change, DEFAULT_PROJECT},
};
use dash_types::ProfileModel;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

pub enum ProfileEdit {
    /// `from` is the profile to copy; without it, the models loaded now.
    Add {
        name: String,
        from: Option<String>,
        description: String,
    },
    Rename {
        name: String,
        to: String,
    },
    Delete {
        name: String,
    },
}

impl App {
    pub async fn edit_profile(&self, edit: ProfileEdit) -> Result<Value, No> {
        // Said at once, not after waiting for the setup to end.
        self.free_to_edit()?;
        let app = self.arc();
        self.act(CancellationToken::new(), async move {
            Ok(match app.free_to_edit() {
                Ok(()) => app.edit_profile_now(edit),
                Err(e) => Err(e.into()),
            })
        })
        .await?
        .map_err(Into::into)
    }

    fn free_to_edit(&self) -> Result<(), String> {
        let live = self.live();
        if live.applying.is_some() {
            return Err("A profile is being set up. Try again when it has finished.".into());
        }
        if live.benching() {
            return Err("A speed test is running. Cancel it first.".into());
        }
        Ok(())
    }

    fn edit_profile_now(&self, edit: ProfileEdit) -> Act<Value> {
        let key = match edit {
            ProfileEdit::Add {
                name,
                from,
                description,
            } => self.add_profile(name.trim(), from.as_deref(), description.trim())?,
            ProfileEdit::Rename { name, to } => self.rename_profile(&name, to.trim())?,
            ProfileEdit::Delete { name } => {
                self.delete_profile(&name)?;
                String::new()
            }
        };
        self.publish();
        Ok(json!({"ok": true, "name": key}))
    }

    fn add_profile(&self, name: &str, from: Option<&str>, description: &str) -> Act<String> {
        let description: &str = &description.chars().take(200).collect::<String>();
        let source = from.map(|f| self.projects.locate(f)).transpose()?;
        let project = source.as_ref().map_or(DEFAULT_PROJECT, |s| &s.0);
        if let Some(e) = self.projects.name_error(project, name, None) {
            return Err(e.into());
        }
        let models;
        let change = match &source {
            Some((_, from)) => Change::Copy {
                from,
                name,
                description,
            },
            None => {
                models = self.loaded_now()?;
                Change::Add {
                    name,
                    models: &models,
                    description,
                }
            }
        };
        self.projects.change(project, &change)?;
        self.log(&format!("profile {project}/{name} added"));
        Ok(format!("{project}/{name}"))
    }

    /// The loaded models, with the context and slots they run with.
    fn loaded_now(&self) -> Act<Vec<ProfileModel>> {
        let models: Vec<ProfileModel> = self
            .state()
            .models
            .iter()
            .filter(|m| m.status == "loaded" || m.status == "sleeping")
            .map(|m| ProfileModel {
                id: m.id.clone(),
                ctx: m.ctx,
                slots: m.slots_conf,
                ..ProfileModel::default()
            })
            .collect();
        if models.is_empty() {
            let why = "No model is loaded. Load the models you want, then add the profile.";
            return Err(why.into());
        }
        Ok(models)
    }

    fn rename_profile(&self, key: &str, to: &str) -> Act<String> {
        let (project, from) = self.unleased(key)?;
        if let Some(e) = self.projects.name_error(&project, to, Some(&from)) {
            return Err(e.into());
        }
        let change = Change::Rename { from: &from, to };
        self.projects.change(&project, &change)?;
        self.follow(&project, &from, Some(to));
        self.book().rename_profile(&project, &from, to);
        self.save_leases();
        self.log(&format!("profile {project}/{from} renamed to {to}"));
        Ok(format!("{project}/{to}"))
    }

    /// Forgets a profile. A running server and its models are left as they are.
    fn delete_profile(&self, key: &str) -> Act {
        let (project, name) = self.unleased(key)?;
        self.projects.change(&project, &Change::Delete(&name))?;
        self.follow(&project, &name, None);
        self.log(&format!("profile {project}/{name} deleted"));
        Ok(())
    }

    /// Project and name of a profile that no program has asked for. One that did, did so by name, so the name is not
    /// changed under it.
    fn unleased(&self, key: &str) -> Act<(String, String)> {
        let (project, name) = self.projects.locate(key)?;
        if self.book().wanted(&project, &name) {
            return Err(format!(
                "A program has a lease on '{name}', or waits for one. Release or deny it under Projects first."
            )
            .into());
        }
        Ok((project, name))
    }

    /// Brings what is known of the running setup and of the last check in line with a new name, or with none.
    fn follow(&self, project: &str, name: &str, to: Option<&str>) {
        let active = self.live().active().cloned();
        if let Some(a) = active.filter(|a| a.project == project && a.name == name) {
            // This forgets the last check too.
            self.set_active(to.map(|to| Active {
                name: to.into(),
                ..a
            }));
            return;
        }
        let mut live = self.live();
        live.last_check.take_if(|c| {
            c.profile.as_deref() == Some(name) && c.project.as_deref() == Some(project)
        });
    }
}
