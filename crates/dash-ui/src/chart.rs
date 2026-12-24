//! One line chart: axes with units, a read-out by pointer or arrow keys, gaps left open, and a table.
use crate::{app::*, fmt, parts::failed, scale};
use dash_types::*;
use leptos::{html, prelude::*};

const HEIGHT: f64 = 206.0;
const TOP: f64 = 26.0;
const BOTTOM: f64 = 24.0;
const LEFT: f64 = 58.0;
const RIGHT: f64 = 12.0;
/// Colours the palette has. Further lines are grey, and told apart by the read-out and the table.
const COLOURS: usize = 8;

/// A dashed line for a known limit, such as the card's memory.
pub type Limit = Option<(&'static str, f64)>;

struct Line {
    label: String,
    class: String,
    points: Vec<Point>,
    pieces: Vec<Vec<(f64, f64)>>,
}

struct Plot {
    lines: Vec<Line>,
    times: Vec<f64>,
    unit: String,
    from: f64,
    to: f64,
    ticks: Vec<f64>,
    /// Seconds shown, when the right end is now.
    ago: Option<f64>,
}

fn colour_of(app: App, name: &str) -> String {
    let at = app
        .colours
        .with_untracked(|c| c.iter().position(|n| n == name))
        .unwrap_or_else(|| {
            app.colours.update_untracked(|c| c.push(name.to_owned()));
            app.colours.with_untracked(Vec::len) - 1
        });
    if at < COLOURS {
        format!("c{}", at + 1)
    } else {
        "c-more".to_owned()
    }
}

/// Steps that are round in the unit the axis shows: 5 GB, not 5,000 MiB.
fn clean_ticks(top: f64, unit: &str) -> Vec<f64> {
    let size = match unit {
        "MiB" if top >= 1024.0 => 1024.0,
        "ms" if top >= 1000.0 => 1000.0,
        _ => 1.0,
    };
    scale::ticks(top / size, 4)
        .into_iter()
        .map(|t| t * size)
        .collect()
}

/// Short enough to stand beside each number.
fn is_short(unit: &str) -> bool {
    matches!(unit, "" | "%" | "MiB" | "ms" | "°C" | "C")
}

/// The number beside a grid line. A unit too long to repeat stands once, above the axis.
fn tick_label(v: f64, top: f64, unit: &str) -> String {
    match unit {
        _ if v == 0.0 => "0".to_owned(),
        "MiB" if top >= 1024.0 => format!("{} GB", fmt::short(v / 1024.0)),
        "ms" if top >= 1000.0 => format!("{} s", fmt::short(v / 1000.0)),
        _ if is_short(unit) => fmt::with_unit(v, unit),
        _ => fmt::short(v),
    }
}

fn plot(app: App, h: &History, title: &str, limit: Limit, ago: Option<f64>) -> Plot {
    let alone = h.series.len() == 1;
    let lines: Vec<Line> = h
        .series
        .iter()
        .map(|s| {
            let label = s.model.clone().unwrap_or_else(|| title.to_owned());
            // A line that is not about a model is the only one of its chart and takes the first colour.
            let class = match &s.model {
                None => "c1".to_owned(),
                // One model's speed has the colour that writing has everywhere on the page.
                Some(_) if alone && s.name == "tps" => "one".to_owned(),
                Some(m) => colour_of(app, m),
            };
            Line {
                label,
                class,
                points: s.points.clone(),
                pieces: scale::pieces(&s.points, h.bucket_s),
            }
        })
        .collect();
    let mut times: Vec<f64> = lines
        .iter()
        .flat_map(|l| l.points.iter().map(|p| p.t))
        .collect();
    times.sort_by(f64::total_cmp);
    times.dedup();
    let unit = h.series.first().map_or(String::new(), |s| s.unit.clone());
    let top = lines
        .iter()
        .flat_map(|l| l.pieces.iter().flatten())
        .map(|p| p.1)
        .fold(0.0, f64::max);
    let top = top.max(limit.map_or(0.0, |l| l.1));
    let ticks = if unit == "%" && top <= 105.0 {
        scale::ticks(100.0, 4)
    } else {
        clean_ticks(top, &unit)
    };
    Plot {
        lines,
        times,
        unit,
        from: h.from,
        to: h.to.max(h.from + 1.0),
        ticks,
        ago,
    }
}

impl Plot {
    fn x(&self, t: f64, width: f64) -> f64 {
        LEFT + (t - self.from) / (self.to - self.from) * (width - LEFT - RIGHT)
    }

    fn y(&self, v: f64) -> f64 {
        let max = self.ticks.last().copied().unwrap_or(1.0);
        TOP + (1.0 - v / max) * (HEIGHT - TOP - BOTTOM)
    }

    fn values_at(&self, t: f64) -> Vec<(String, String, Option<f64>)> {
        let at = |l: &Line| l.points.iter().find(|p| p.t == t).and_then(|p| p.v);
        self.lines
            .iter()
            .map(|l| (l.label.clone(), l.class.clone(), at(l)))
            .collect()
    }

    fn time_label(&self, t: f64) -> String {
        if self.to - self.from > 86400.0 {
            fmt::stamp(t)
        } else {
            fmt::clock(t, false)
        }
    }
}

#[component]
pub fn Chart(
    title: &'static str,
    /// What the line means and which way is good.
    about: &'static str,
    metric: &'static str,
    from: Fetched<History>,
    #[prop(into)] limit: Signal<Limit>,
    /// Set when the chart ends now: its axis then counts back.
    #[prop(into, optional)]
    ago: Signal<Option<f64>>,
    /// Words in place of a number, for a line's name and a time.
    #[prop(optional, into)]
    says: Says,
    /// Shown between the title and the lines.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let app = app();
    let plotted = Memo::new_with_compare(
        move |_| {
            from.data.with(|h| {
                h.as_ref()
                    .map(|h| std::sync::Arc::new(plot(app, h, title, limit.get(), ago.get())))
            })
        },
        |a, b| match (
            a.as_ref().and_then(|a| a.as_ref()),
            b.as_ref().and_then(|b| b.as_ref()),
        ) {
            (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        },
    );
    let frame = NodeRef::<html::Div>::new();
    let width = RwSignal::new(600.0_f64);
    let measure = move || {
        if let Some(f) = frame.get_untracked() {
            let now = f64::from(f.client_width());
            if now > 0.0 && (now - width.get_untracked()).abs() > 0.5 {
                width.set(now);
            }
        }
    };
    Effect::new(move |_| {
        frame.track();
        plotted.track(); // hidden, and so without a width, until there is something to draw
        request_animation_frame(measure);
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| measure());
    on_cleanup(move || resized.remove());

    // The time under the pointer, or chosen by key. None shows the latest reading.
    let at = RwSignal::new(None::<f64>);
    let has_any = Memo::new(move |_| {
        plotted.with(|p| {
            p.as_ref()
                .is_some_and(|p| p.lines.iter().any(|l| !l.pieces.is_empty()))
        })
    });
    let shown_at = Memo::new(move |_| {
        plotted.with(|p| {
            let p = p.as_ref()?;
            match at.get().and_then(|t| scale::nearest(&p.times, t)) {
                Some(i) => p.times.get(i).copied(),
                None => p
                    .lines
                    .iter()
                    .filter_map(|l| l.pieces.last()?.last())
                    .map(|p| p.0)
                    .reduce(f64::max),
            }
        })
    });
    let point = move |e: leptos::ev::PointerEvent| {
        let Some(f) = frame.get_untracked() else {
            return;
        };
        let px = f64::from(e.client_x()) - f.get_bounding_client_rect().left();
        plotted.with_untracked(|p| {
            if let Some(p) = p {
                let inner = width.get_untracked() - LEFT - RIGHT;
                at.set(Some(
                    p.from + ((px - LEFT) / inner).clamp(0.0, 1.0) * (p.to - p.from),
                ));
            }
        });
    };
    let step = move |e: leptos::ev::KeyboardEvent| {
        let key = e.key();
        plotted.with_untracked(|p| {
            let Some(p) = p else { return };
            let Some(last) = p.times.len().checked_sub(1) else {
                return;
            };
            let now = shown_at
                .get_untracked()
                .and_then(|t| scale::nearest(&p.times, t))
                .unwrap_or(last);
            let to = match key.as_str() {
                "ArrowLeft" => now.saturating_sub(1),
                "ArrowRight" => (now + 1).min(last),
                "PageUp" => now.saturating_sub(10),
                "PageDown" => (now + 10).min(last),
                "Home" => 0,
                "End" => last,
                "Escape" => return at.set(None),
                _ => return,
            };
            e.prevent_default();
            at.set(p.times.get(to).copied());
        });
    };
    let readout = move || {
        plotted.with(|p| {
        let p = p.as_ref()?;
        let t = shown_at.get()?;
        let when = if at.with(Option::is_some) { "At" } else { "Latest reading," };
        let rows = p.values_at(t).into_iter().map(|(label, class, v)| view! {
            <span class="key">
                <svg width="14" height="8" aria-hidden="true"><line class=class x1="1" x2="13" y1="4" y2="4" /></svg>
                <b>{value(says, &label, t, v, &p.unit)}</b>
                " "<span class="dim">{label}</span>
            </span>
        }).collect_view();
        Some(view! { <span class="dim">{when}" "{fmt::stamp(t)}</span>{rows} })
    })
    };
    let open = RwSignal::new(false);
    view! {
        <figure class="chart" data-metric=metric class:loading=move || from.loading.get()>
            <figcaption class="row apart"><h3>{title}</h3><span class="small dim">{about}</span></figcaption>
            {children.map(|c| c())}
            {move || from.error.get().map(failed)}
            {move || (!has_any.get() && from.data.with(Option::is_some)).then(|| view! { <p class="dim empty">"No readings in this time."</p> })}
            {move || (from.data.with(Option::is_none) && from.error.with(Option::is_none)).then(|| view! { <p class="dim empty">"Loading…"</p> })}
            <div hidden=move || !has_any.get()>
                <div class="readout" aria-live=move || if at.with(Option::is_some) { "polite" } else { "off" }>{readout}</div>
                <div
                    class="frame"
                    node_ref=frame
                    tabindex="0"
                    role="group"
                    aria-label=format!("{title}, line chart. Left and right arrows read each point; the table below holds them all.")
                    on:pointermove=point
                    on:pointerdown=point
                    on:pointerleave=move |_| at.set(None)
                    on:keydown=step
                    on:blur=move |_| at.set(None)
                >
                    <svg width="100%" height=HEIGHT aria-hidden="true">
                        {move || plotted.with(|p| p.as_ref().map(|p| drawing(p, width.get(), limit.get())))}
                        {move || plotted.with(|p| {
                            let p = p.as_ref()?;
                            at.get()?;
                            let t = shown_at.get()?;
                            let x = p.x(t, width.get());
                            let dots = p.values_at(t).into_iter().filter_map(|(_, class, v)| {
                                let y = p.y(v?);
                                Some(view! { <circle class=format!("pt {class}") cx=x cy=y r="4" /> })
                            }).collect_view();
                            Some(view! { <line class="cross" x1=x x2=x y1=TOP y2=HEIGHT - BOTTOM />{dots} })
                        })}
                    </svg>
                </div>
                <details class="plain" on:toggle=move |e| {
                    let d = event_target::<web_sys::Element>(&e);
                    open.set(d.has_attribute("open"));
                }>
                    <summary>"Show as a table"</summary>
                    {move || open.get().then(|| plotted.with(|p| p.as_ref().map(|p| table(p, title, says))))}
                </details>
            </div>
        </figure>
    }
}

type Says = Option<Callback<(String, f64), Option<&'static str>>>;

fn value(says: Says, label: &str, t: f64, v: Option<f64>, unit: &str) -> String {
    let Some(v) = v else {
        return "no reading".into();
    };
    match says.and_then(|s| s.run((label.to_owned(), t))) {
        Some(words) => words.to_owned(),
        None => fmt::with_unit(v, unit),
    }
}

fn drawing(p: &Plot, width: f64, limit: Limit) -> impl IntoView + use<> {
    let top = p.ticks.last().copied().unwrap_or(1.0);
    let grid = p
        .ticks
        .iter()
        .map(|v| {
            let y = p.y(*v);
            view! {
                <line class="grid" x1=LEFT x2=width - RIGHT y1=y y2=y />
                <text x=LEFT - 6.0 y=y + 4.0 text-anchor="end">{tick_label(*v, top, &p.unit)}</text>
            }
        })
        .collect_view();
    let unit = (!is_short(&p.unit)).then(|| view! { <text x="0" y="12">{p.unit.clone()}</text> });
    let span = p.to - p.from;
    let step = scale::time_step(span, ((width - LEFT) / 100.0).max(2.0) as usize);
    // Ticks fall on local round times, also where the zone is off by half an hour.
    let zone = js_sys::Date::new(&(p.from * 1000.0).into()).get_timezone_offset() * 60.0;
    let first = ((p.from - zone) / step).ceil() * step + zone;
    let back = p.ago.map(|s| {
        let min = |s: f64| format!("{} min ago", fmt::short(s / 60.0));
        [
            (LEFT, min(s), "start"),
            ((LEFT + width - RIGHT) / 2.0, min(s / 2.0), "middle"),
            (width - RIGHT, "now".to_owned(), "end"),
        ]
        .map(|(x, words, anchor)| view! { <text x=x y=HEIGHT - 6.0 text-anchor=anchor>{words}</text> })
    });
    let times = (0..if back.is_some() { 0 } else { 60 })
        .map(|i| first + f64::from(i) * step)
        .take_while(|t| *t <= p.to)
        .map(|t| {
            let x = p.x(t, width);
            let label = p.time_label(t);
            // Half a label hangs over each side of its tick; near the ends it would be cut off.
            let half = label.len() as f64 * 3.4;
            (x - half > LEFT - 20.0 && x + half < width).then(|| {
                view! {
                    <line class="grid" x1=x x2=x y1=HEIGHT - BOTTOM y2=HEIGHT - BOTTOM + 4.0 />
                    <text x=x y=HEIGHT - 6.0 text-anchor="middle">{label}</text>
                }
            })
        })
        .collect_view();
    let line = limit.map(|(name, v)| {
        let y = p.y(v);
        view! {
            <line class="limit" x1=LEFT x2=width - RIGHT y1=y y2=y />
            <text x=width - RIGHT y=y - 5.0 text-anchor="end">{format!("{name} {}", fmt::with_unit(v, &p.unit))}</text>
        }
    });
    let lines = p.lines.iter().flat_map(|l| l.pieces.iter().map(|piece| {
        let class = l.class.clone();
        match piece.as_slice() {
            // A lone reading between two gaps has no line to belong to.
            [(t, v)] => view! { <circle class=format!("lone {class}") cx=p.x(*t, width) cy=p.y(*v) r="2.5" /> }.into_any(),
            many => {
                let points: Vec<String> = many.iter().map(|(t, v)| format!("{:.1},{:.1}", p.x(*t, width), p.y(*v))).collect();
                view! { <polyline class=format!("line {class}") points=points.join(" ") /> }.into_any()
            }
        }
    })).collect_view();
    view! { {grid} {unit} {times} {back} {line} {lines} }
}

fn table(p: &Plot, title: &str, says: Says) -> impl IntoView + use<> {
    let heads = p
        .lines
        .iter()
        .map(|l| view! { <th class="r">{l.label.clone()}</th> })
        .collect_view();
    let rows = p
        .times
        .iter()
        .rev()
        .map(|t| {
            let cells = p
                .values_at(*t)
                .into_iter()
                .map(|(label, _, v)| {
                    view! {
                        <td class="r">{value(says, &label, *t, v, &p.unit)}</td>
                    }
                })
                .collect_view();
            view! { <tr><td class="mono">{fmt::stamp(*t)}</td>{cells}</tr> }
        })
        .collect_view();
    view! {
        <div class="scroll" tabindex="0" role="region" aria-label=format!("{title}, table")>
            <table><thead><tr><th>"Time"</th>{heads}</tr></thead><tbody>{rows}</tbody></table>
        </div>
    }
}
