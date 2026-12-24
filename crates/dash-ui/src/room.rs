//! Whether a model fits on the card, beside what is loaded there now and by itself.
use crate::fmt;

/// What holds the card's memory. MiB.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Card {
    pub total: f64,
    pub used: Option<f64>,
    /// Programs that are not our models. Unknown when the memory of one of ours is.
    pub strangers: Option<f64>,
    /// Our other loaded models.
    pub others: Vec<(String, Option<f64>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// `fits`, `tight`, `beside`, `spills` or `unknown`.
    pub verdict: &'static str,
    pub text: String,
    /// What the bar shows before the model itself: whose memory, and how much.
    pub taken: Vec<(&'static str, f64)>,
}

/// In GB like the figures of the bar, but never "0.0 GB".
fn size(mib: f64) -> String {
    if mib < 52.0 {
        fmt::mem(mib)
    } else {
        fmt::gb(mib)
    }
}

pub fn judge(need: f64, margin: f64, card: &Card) -> Answer {
    let names = |l: &[(String, Option<f64>)]| {
        let l: Vec<_> = l.iter().map(|o| o.0.as_str()).collect();
        let one = l.len() == 1;
        (l.join(" and "), if one { "which is" } else { "which are" })
    };
    let answer = |verdict, text, taken| Answer {
        verdict,
        text,
        taken,
    };
    let known: Option<f64> = card.others.iter().map(|o| o.1).sum();
    let (Some(strangers), Some(others)) = (card.strangers, known) else {
        if need > card.total {
            let short = size(need - card.total);
            let text =
                format!("Does not fit: at least {short} short, even with nothing else loaded.");
            return answer("spills", text, vec![]);
        }
        // Everything in use now counts as in the way. If it fits even so, it fits.
        let taken = card.used.map(|u| ("In use now", u)).into_iter().collect();
        let left = card.used.map(|u| card.total - u - need);
        if let Some(left) = left.filter(|l| *l >= margin) {
            let text = format!("Fits, with at least {} to spare.", size(left));
            return answer("fits", text, taken);
        }
        let unknown: Vec<_> = card
            .others
            .iter()
            .filter(|o| o.1.is_none())
            .cloned()
            .collect();
        let text = if unknown.is_empty() {
            "Whether it fits is not known: how much of the card is in use could not be measured."
                .into()
        } else {
            let (who, which) = names(&unknown);
            format!(
                "Whether it fits beside {who}, {which} loaded now, is not known: that memory could not be measured."
            )
        };
        return answer("unknown", text, taken);
    };
    let alone = card.total - strangers - need;
    let programs = ("Other programs", strangers);
    if alone < 0.0 {
        let short = size(-alone);
        let text = format!("Does not fit: about {short} short, even with nothing else loaded.");
        return answer("spills", text, vec![programs]);
    }
    let left = alone - others;
    let mut taken = vec![programs];
    if !card.others.is_empty() {
        taken.push(("Other loaded models", others));
    }
    if left < 0.0 {
        let (who, which) = names(&card.others);
        let short = size(-left);
        let text = format!(
            "Fits by itself, but not beside {who}, {which} loaded now: about {short} short."
        );
        answer("beside", text, taken)
    } else if left < margin {
        let text = format!("Fits, but only just: {} to spare.", size(left));
        answer("tight", text, taken)
    } else {
        answer(
            "fits",
            format!("Fits, with {} to spare.", size(left)),
            taken,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(strangers: Option<f64>, others: &[(&str, Option<f64>)]) -> Card {
        Card {
            total: 10240.0,
            used: Some(9420.0),
            strangers,
            others: others.iter().map(|o| (o.0.to_owned(), o.1)).collect(),
        }
    }

    #[test]
    fn beside_the_others_by_itself_or_not_at_all() {
        let says = |need, c: &Card| {
            let a = judge(need, 600.0, c);
            (a.verdict, a.text)
        };
        let two = card(Some(700.0), &[("big", Some(7105.0))]);
        assert_eq!(
            says(1600.0, &two),
            ("fits", "Fits, with 0.8 GB to spare.".into())
        );
        assert_eq!(
            says(2200.0, &two),
            ("tight", "Fits, but only just: 0.2 GB to spare.".into())
        );
        let text = "Fits by itself, but not beside big, which is loaded now: about 0.6 GB short.";
        assert_eq!(says(3000.0, &two), ("beside", text.into()));
        let text = "Does not fit: about 1.4 GB short, even with nothing else loaded.";
        assert_eq!(says(11000.0, &two), ("spills", text.into()));
        let three = card(
            Some(700.0),
            &[("big", Some(7105.0)), ("small", Some(1500.0))],
        );
        let text = "Fits by itself, but not beside big and small, which are loaded now: about 2.0 GB short.";
        assert_eq!(says(3000.0, &three), ("beside", text.into()));
        assert_eq!(
            judge(3000.0, 600.0, &three).taken,
            [("Other programs", 700.0), ("Other loaded models", 8605.0)]
        );
        assert_eq!(
            judge(11000.0, 600.0, &three).taken,
            [("Other programs", 700.0)]
        );
    }

    #[test]
    fn what_was_not_measured_is_not_guessed() {
        let c = card(None, &[("big", None)]);
        assert_eq!(
            judge(100.0, 600.0, &c).text,
            "Fits, with at least 0.7 GB to spare."
        );
        let a = judge(3000.0, 600.0, &c);
        assert_eq!(a.verdict, "unknown");
        assert!(
            a.text
                .contains("beside big, which is loaded now, is not known")
        );
        assert_eq!(judge(10300.0, 600.0, &c).verdict, "spills");
        let nothing = Card {
            used: None,
            ..card(None, &[])
        };
        assert_eq!(judge(100.0, 600.0, &nothing).verdict, "unknown");
        // More than the whole card holds: nothing unknown can change that.
        assert_eq!(judge(10300.0, 600.0, &nothing).verdict, "spills");
    }
}
