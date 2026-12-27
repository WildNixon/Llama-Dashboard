//! Adding, renaming and deleting profiles from the page.
use crate::{App, No, app::Act, live::Active, projects::DEFAULT_PROJECT};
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
        let description: String = description.chars().take(200).collect();
        let source = from.map(|f| self.projects.locate(f)).transpose()?;
        let project = source
            .as_ref()
            .map_or(DEFAULT_PROJECT, |s| s.0.as_str())
            .to_owned();
        if let Some(e) = self.projects.name_error(&project, name, None) {
            return Err(e.into());
        }
        match &source {
            Some((_, from)) => self.projects.copy(&project, from, name, &description)?,
            None => {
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
                    return Err(
                        "No model is loaded. Load the models you want, then add the profile."
                            .into(),
                    );
                }
                self.projects.add(name, &models, &description)?;
            }
        }
        self.log(&format!("profile {project}/{name} added"));
        Ok(format!("{project}/{name}"))
    }

    /// A program that asked for a profile asks by name, so its name is not changed under it.
    fn not_leased(&self, project: &str, name: &str) -> Act {
        if self.book().wanted(project, name) {
            return Err(format!(
                "A program has a lease on '{name}', or waits for one. Release or deny it under Projects first."
            )
            .into());
        }
        Ok(())
    }

    fn is_set_up(active: &Option<Active>, project: &str, name: &str) -> Option<Active> {
        active
            .clone()
            .filter(|a| a.project == project && a.name == name)
    }

    fn rename_profile(&self, key: &str, to: &str) -> Act<String> {
        let (project, from) = self.projects.locate(key)?;
        self.not_leased(&project, &from)?;
        if let Some(e) = self.projects.name_error(&project, to, Some(&from)) {
            return Err(e.into());
        }
        self.projects.rename(&project, &from, to)?;
        let active = self.live().active().cloned();
        if let Some(a) = Self::is_set_up(&active, &project, &from) {
            self.set_active(Some(Active {
                name: to.into(),
                ..a
            }));
        } else {
            self.forget_check(&project, &from);
        }
        self.book().rename_profile(&project, &from, to);
        self.save_leases();
        self.log(&format!("profile {project}/{from} renamed to {to}"));
        Ok(format!("{project}/{to}"))
    }

    /// Forgets a profile. A running server and its models are left as they are.
    fn delete_profile(&self, key: &str) -> Act {
        let (project, name) = self.projects.locate(key)?;
        self.not_leased(&project, &name)?;
        self.projects.delete(&project, &name)?;
        let active = self.live().active().cloned();
        if Self::is_set_up(&active, &project, &name).is_some() {
            self.set_active(None);
        } else {
            self.forget_check(&project, &name);
        }
        self.log(&format!("profile {project}/{name} deleted"));
        Ok(())
    }

    fn forget_check(&self, project: &str, name: &str) {
        let mut live = self.live();
        let it = live.last_check.as_ref().is_some_and(|c| {
            c.profile.as_deref() == Some(name) && c.project.as_deref() == Some(project)
        });
        if it {
            live.last_check = None;
        }
    }
}
