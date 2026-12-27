//! Forms, review and Apply for the parameters of the ZFS module.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use super::auth::WriteSession;
use super::{App, ValidForm, Verifier, Visit, checkbox};
use crate::messages::{Kind, PARAMETER_RISK, problem};
use crate::preview::{Refusal, Refused, refuse};
use crate::view::host::{self as view, ArcForm, ParameterForm, share};
use crate::view::{Outcome, Step};
use crate::workflow::parameters::{self as flow, Reviewed};
use crate::workflow::plans::Taken;
use crate::workflow::{self, Problem};
use zino_core::format::{gib_bytes, iec, percent_bytes, size, size_bytes};
use zino_core::parameter::change::{
    ARC_MAX, ARC_MIN, Kind as Form, LEAST_ARC_MAX, OWN, ParameterPlan, Step as Changed, write,
};
use zino_core::parameter::{self, DIRECTORY, Module, Parameter, Source, number};
use zino_core::query::Runner;
use zino_helper::Payload;

impl<R: Runner, V: Verifier> App<R, V> {
    /// Why no parameter of `module` can change, as text for a page.
    pub(super) async fn parameter_note(
        &self,
        visit: &Visit,
        module: &Module,
    ) -> Result<(), String> {
        visit.may_change()?;
        module.ready().map_err(|refused| {
            let text = flow::refusal(refused).problem;
            text.replace(" Nothing was planned.", "")
        })?;
        let access = flow::access(self.socket()).await;
        access.map_err(|denied| problem::access(&denied, Kind::Parameters, "", self.start()))
    }
}

/// One request about parameters, whose refusals all look alike.
struct Ask<'a, R, V> {
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    heading: String,
}

impl<R: Runner, V: Verifier> Ask<'_, R, V> {
    async fn refuse(&self, problem: Problem) -> Response {
        let outcome = Outcome::host(&self.heading);
        let visit = &self.session.visit;
        self.app
            .refuse(visit, outcome, &problem, Kind::Parameters, "")
            .await
    }

    /// The module, if a parameter can change at all.
    async fn module(&self) -> Result<Module, Response> {
        if let Err(denied) = flow::access(self.app.socket()).await {
            return Err(self.refuse(Problem::Access(denied)).await);
        }
        let module = parameter::observe(&self.app.runner).await;
        match module.ready() {
            Ok(()) => Ok(module),
            Err(refused) => Err(self.refuse(Problem::Planning(flow::refusal(refused))).await),
        }
    }

    async fn parameter<'m>(
        &self,
        module: &'m Module,
        name: &str,
    ) -> Result<&'m Parameter, Response> {
        let refusal = match module.parameter(name) {
            None => refuse(
                Refused::NotFound,
                "The module has no such parameter. Nothing was planned.".into(),
            ),
            Some(parameter) => match parameter.editable() {
                Ok(()) => return Ok(parameter),
                Err(why) => refuse(Refused::Invalid, format!("{why} Nothing was planned.")),
            },
        };
        Err(self.refuse(Problem::Planning(refusal)).await)
    }

    async fn saved(&self, module: &Module) -> Response {
        let app = self.app;
        let mut outcome = Outcome::host("Saved in the draft");
        outcome.message = Some(match app.parameters.len() {
            0 => "These values would change nothing, so the draft is empty.".into(),
            1 => "One change waits for its review. The host is unchanged.".into(),
            count => format!("{count} changes wait for their review. The host is unchanged."),
        });
        let plan = ParameterPlan::inspect(module, &app.parameters.wanted());
        let warnings = plan.as_ref().map(doubtful).unwrap_or_default();
        outcome.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
        outcome.draft = app.parameters.len() > 0;
        app.outcome(&self.session.visit, StatusCode::OK, outcome)
            .await
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Name {
    name: String,
}

pub(super) async fn form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(Name { name }): ValidForm<Name>,
) -> Result<Response, Response> {
    let ask = asking(&app, &session, &name);
    let module = ask.module().await?;
    let parameter = ask.parameter(&module, &name).await?;
    let drafted = app.parameters.wanted().remove(&name).flatten();
    let saved = parameter.saved.as_ref().map(|saved| saved.value.clone());
    let running = parameter.current().unwrap_or_default();
    let mut value = drafted.or(saved).unwrap_or_else(|| running.into());
    // Another file may hold it as `0x10`, which no form accepts.
    if let Form::Number { .. } = parameter.kind() {
        value = number(&value).map_or(value, |number| number.to_string());
    }
    Ok(show(&ask, &module, parameter, value, None).await)
}

fn asking<'a, R, V>(
    app: &'a Arc<App<R, V>>,
    session: &'a WriteSession,
    name: &str,
) -> Ask<'a, R, V> {
    Ask {
        app,
        session,
        heading: format!("Change {name}"),
    }
}

async fn show<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    module: &Module,
    parameter: &Parameter,
    value: String,
    refusal: Option<Refusal>,
) -> Response {
    let place = ("/host", ask.heading.as_str());
    let own = module
        .own()
        .is_ok_and(|own| own.contains_key(&parameter.name));
    let visit = &ask.session.visit;
    ask.app
        .form(visit, place, refusal, |found, frame, status, problem| {
            let form = ParameterForm::new(parameter, value, own, problem);
            view::change(found, frame, status, form)
        })
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submitted {
    name: String,
    value: String,
    #[serde(default, deserialize_with = "checkbox")]
    reset: bool,
}

/// Check one value and put it into the draft.
pub(super) async fn save<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Submitted>,
) -> Result<Response, Response> {
    let ask = asking(&app, &session, &form.name);
    let module = ask.module().await?;
    let parameter = ask.parameter(&module, &form.name).await?;
    let value = form.value.trim().to_owned();
    let wanted = (!form.reset).then(|| value.clone());
    match flow::save(&app.parameters, &module, &form.name, wanted) {
        Ok(()) => Ok(ask.saved(&module).await),
        Err(why) => Ok(show(&ask, &module, parameter, value, Some(why)).await),
    }
}

/// The limit as the form first shows it, exact and with its unit. Empty is up to ZFS.
fn limit<R: Runner, V: Verifier>(app: &App<R, V>, module: &Module, name: &str) -> String {
    let Some(parameter) = module.parameter(name) else {
        return String::new();
    };
    let value = match app.parameters.wanted().remove(name) {
        Some(drafted) => {
            if let Some(typed) = drafted
                .as_ref()
                .and_then(|bytes| app.parameters.typed(name, bytes))
            {
                return typed;
            }
            drafted
        }
        None => {
            let saved = parameter.saved.as_ref().map(|saved| saved.value.as_str());
            let running = parameter.current().filter(|value| *value != "0");
            saved.or(running).map(str::to_owned)
        }
    };
    let Some(value) = value else {
        return String::new();
    };
    let Some(bytes) = number(&value).and_then(|bytes| u64::try_from(bytes).ok()) else {
        return String::new();
    };
    match size(bytes) {
        // Without a unit it would count as GiB.
        plain if bytes != 0 && plain == bytes.to_string() => format!("{plain}B"),
        size => size,
    }
}

/// Whether the limit that the form first shows is neither in the draft nor both running and saved.
fn unsettled<R: Runner, V: Verifier>(app: &App<R, V>, module: &Module, name: &str) -> bool {
    let settled = |parameter: &Parameter| match &parameter.saved {
        Some(_) => parameter.pending().is_none(),
        None => parameter.current() == Some("0"),
    };
    !app.parameters.wanted().contains_key(name) && !module.parameter(name).is_some_and(settled)
}

/// Bytes from `4`, `4G`, `512M` or `50%`, or what to enter instead.
fn limit_bytes(text: &str, memory: Option<u64>) -> Result<u64, &'static str> {
    if let Some(number) = text.strip_suffix('%') {
        let memory =
            memory.ok_or("The memory of the host is unknown, so enter a size, for example 4G.")?;
        return percent_bytes(number.trim_end(), memory).ok_or(
            "Enter a percentage above 0 and at most 100, for example 50%. It must make at least 1 MiB.",
        );
    }
    // A GiB may have any fraction, with or without its unit.
    let upper = text.to_ascii_uppercase();
    let mut units = ["GIB", "GB", "G"].iter();
    let number = units.find_map(|unit| upper.strip_suffix(unit));
    let number = number.unwrap_or(&upper).trim_end();
    let bytes = match number.bytes().all(|b| b == b'.' || b.is_ascii_digit()) {
        true => gib_bytes(number),
        false => size_bytes(text),
    };
    bytes.ok_or("Enter a size, for example 4G, 512M or 50%. Without a unit it counts as GiB.")
}

const ARC: &str = "ARC limits";

pub(super) async fn arc_form<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        heading: ARC.into(),
    };
    let module = ask.module().await?;
    let values = [ARC_MAX, ARC_MIN].map(|name| limit(&app, &module, name));
    Ok(show_arc(&ask, &module, values, None).await)
}

async fn show_arc<R: Runner, V: Verifier>(
    ask: &Ask<'_, R, V>,
    module: &Module,
    values: [String; 2],
    refusal: Option<Refusal>,
) -> Response {
    let visit = &ask.session.visit;
    let place = ("/host", ARC);
    ask.app
        .form(visit, place, refusal, |found, frame, status, problem| {
            view::arc(found, frame, status, ArcForm::new(module, values, problem))
        })
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Limits {
    max: String,
    min: String,
}

/// What a field asks for, or why it cannot be that.
fn wanted_limit(module: &Module, name: &str, text: &str) -> Result<Option<String>, Refusal> {
    let refused = |why: String| Err(refuse(Refused::Invalid, why));
    if !text.is_empty() {
        return match limit_bytes(text, module.memory()) {
            Ok(bytes) => Ok(Some(bytes.to_string())),
            Err(hint) => refused(format!("{name}: {hint}")),
        };
    }
    let own = module.own().unwrap_or_default();
    let saved = module.parameter(name).and_then(|p| p.saved.as_ref());
    match saved.and_then(|saved| saved.source.as_ref()) {
        Some(source) if !own.contains_key(name) => refused(format!(
            "{} sets {name}, which Zino leaves alone. Enter 0 to let ZFS choose after a restart.",
            view::source(source)
        )),
        _ => Ok(None),
    }
}

pub(super) async fn save_arc<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<Limits>,
) -> Result<Response, Response> {
    let ask = Ask {
        app: &app,
        session: &session,
        heading: ARC.into(),
    };
    let module = ask.module().await?;
    let fields = [(ARC_MAX, form.max), (ARC_MIN, form.min)];
    let fields = fields.map(|(name, text)| (name, text.trim().to_owned()));
    let shown = |(name, text): &(&str, String)| *text == limit(&app, &module, name);
    // Whoever changes nothing wants the limits as they are shown, also after a restart.
    let as_shown = fields.iter().all(shown);
    let mut wanted = Vec::new();
    for field in &fields {
        let (name, text) = field;
        // A percentage counted once, and an empty field may stand for another file.
        if shown(field) && !(as_shown && unsettled(&app, &module, name)) {
            continue;
        }
        match wanted_limit(&module, name, text) {
            Ok(value) => wanted.push((*name, value, text)),
            Err(why) => {
                let values = fields.map(|(_, text)| text);
                return Ok(show_arc(&ask, &module, values, Some(why)).await);
            }
        }
    }
    for (name, value, text) in wanted {
        let typed = value.clone().filter(|_| text.ends_with('%'));
        app.parameters
            .remember(name, typed.map(|bytes| (bytes, text.clone())));
        if let Err(why) = flow::save(&app.parameters, &module, name, value) {
            let values = fields.map(|(_, text)| text);
            return Ok(show_arc(&ask, &module, values, Some(why)).await);
        }
    }
    Ok(ask.saved(&module).await)
}

pub(super) async fn discard<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
) -> Response {
    app.parameters.clear();
    Redirect::to("/host").into_response()
}

pub(super) async fn review<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
) -> Result<Response, Response> {
    review_draft(&app, &session, None).await
}

/// Review the whole draft against the host as it is now.
async fn review_draft<R: Runner, V: Verifier>(
    app: &Arc<App<R, V>>,
    session: &WriteSession,
    notice: Option<Problem>,
) -> Result<Response, Response> {
    let ask = Ask {
        app,
        session,
        heading: "Review parameters".into(),
    };
    ask.module().await?;
    let reviewed = match flow::review(&app.runner, app.parameters.wanted()).await {
        Ok(reviewed) => reviewed,
        Err(why) => return Err(ask.refuse(Problem::Planning(why)).await),
    };
    let plan = &reviewed.plan;
    let mut outcome = Outcome::host(&ask.heading);
    outcome.step = Some(Step::Review);
    outcome.message = Some("The helper first gives the values to the running module. It saves them only if the module takes all of them, otherwise the former values return.".into());
    let mut warnings = doubtful(plan);
    if plan.steps.iter().any(|step| !is_limit(&step.name)) {
        warnings.insert(0, PARAMETER_RISK.into());
    }
    outcome.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    let difference = difference(plan);
    if !difference.is_empty() {
        outcome.differences.push((OWN, difference));
    }
    let memory = plan.limits.memory;
    outcome.state = plan.steps.iter().map(|step| effect(step, memory)).collect();
    let commands = plan.running().into_iter().map(|step| {
        let value = step.value.as_deref().unwrap_or_default();
        format!("echo '{value}' > {DIRECTORY}/{}", step.name)
    });
    let commands: Vec<_> = commands.collect();
    outcome.command = (!commands.is_empty()).then(|| commands.join("\n"));
    let Some(id) = app.parameter_plans.insert(&session.token, reviewed, None) else {
        return Err(ask.refuse(Problem::NoPlan).await);
    };
    outcome.plan = Some(id);
    if let Some(notice) = notice {
        outcome.notice(&notice, Kind::Parameters, "", app.start());
    }
    Ok(app.outcome(&session.visit, StatusCode::OK, outcome).await)
}

/// Take one change out of the draft, whatever became of its parameter.
pub(super) async fn remove<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    _session: WriteSession,
    ValidForm(Name { name }): ValidForm<Name>,
) -> Response {
    app.parameters.remove(&name);
    Redirect::to("/host").into_response()
}

fn is_limit(name: &str) -> bool {
    [ARC_MAX, ARC_MIN].contains(&name)
}

/// Removed and added lines of Zino's file.
fn difference(plan: &ParameterPlan) -> String {
    let [before, after] = [&plan.before, &plan.after].map(|lines| write(lines).unwrap_or_default());
    let lines = |sign: &'static str, some: &str, others: &str| {
        let others: Vec<_> = others.lines().map(str::to_owned).collect();
        let changed = some
            .lines()
            .filter(|line| !others.iter().any(|o| o == line));
        changed
            .map(|line| format!("{sign} {line}"))
            .collect::<Vec<_>>()
    };
    let removed = lines("-", &before, &after);
    [removed, lines("+", &after, &before)].concat().join("\n")
}

/// A value, and for a limit of the ARC also its size.
fn sized(name: &str, value: &str, memory: Option<u64>) -> String {
    let size = value.parse().ok().filter(|bytes| *bytes > 0);
    let size = size.filter(|_| is_limit(name)).map(|bytes| {
        let share = share(bytes, memory).map(|share| format!(", {share}"));
        format!(" ({}{})", iec(bytes), share.unwrap_or_default())
    });
    format!("{value}{}", size.unwrap_or_default())
}

/// The old and the new value of one parameter, for its result and its task.
fn replaced(step: &Changed, memory: Option<u64>) -> String {
    let (name, current) = (&step.name, step.current());
    let sized = |value: &str| sized(name, value, memory);
    let next = step.next.as_ref().map(|next| sized(&next.value));
    match &step.value {
        Some(value) if value == current => format!("{name}: {}, now saved", sized(value)),
        Some(value) => {
            let later = if step.changeable {
                ""
            } else {
                " after a restart"
            };
            format!("{name}: {} → {}{later}", sized(current), sized(value))
        }
        None => format!(
            "{name}: {} → {} after a restart",
            sized(current),
            next.unwrap_or("the default of ZFS".into())
        ),
    }
}

/// What the task is called: the first changes, each shortened, and how many follow.
fn task(plan: &ParameterPlan) -> String {
    const SHOWN: usize = 3;
    let short = |step| {
        let text = replaced(step, None);
        match text.char_indices().nth(100) {
            Some((end, _)) => format!("{}…", &text[..end]),
            None => text,
        }
    };
    let mut names: Vec<_> = plan.steps.iter().take(SHOWN).map(short).collect();
    if let Some(more) = plan.steps.len().checked_sub(SHOWN).filter(|more| *more > 0) {
        names.push(format!("{more} more"));
    }
    names.join(", ")
}

/// What happens to one parameter, now and at the next start.
fn effect(step: &Changed, memory: Option<u64>) -> String {
    let (name, current) = (&step.name, step.current());
    let Some(value) = &step.value else {
        let next = match &step.next {
            Some(next) => format!("{}{}", next.value, from(next.source.as_ref())),
            None => "the default of ZFS".into(),
        };
        return format!("{name}: {current} stays until a restart. After that, {next} counts.");
    };
    let new = sized(name, value, memory);
    let mut text = match (step.changeable, value == current) {
        (true, true) => format!("{name}: {new}, as it runs already"),
        (true, false) => format!("{name}: {new} instead of {current}, at once"),
        (false, _) => format!(
            "{name}: {new} instead of {current}, only after a restart. Nothing can try it before, so a mistake shows only at the next start"
        ),
    };
    if let Some(saved) = step.saved.as_ref().filter(|saved| saved.value != *value) {
        text += &format!(
            ". It replaces the saved {}{}",
            saved.value,
            from(saved.source.as_ref())
        );
    }
    if is_limit(name) && value == "0" {
        text += ". ZFS keeps the limit in use until a restart";
    }
    text + "."
}

fn from(source: Option<&Source>) -> String {
    let source = source.map(|source| format!(" from {}", view::source(source)));
    source.unwrap_or_default()
}

/// Everything that can be saved but may not work at the next start, or will not count.
fn doubtful(plan: &ParameterPlan) -> Vec<String> {
    let mut warnings = Vec::new();
    for step in &plan.steps {
        let name = &step.name;
        if step.untried() {
            let value = step.value.as_deref().unwrap_or_default();
            warnings.push(format!(
                "Nobody has tried whether ZFS loads with {name}={value}. If it does not, no pool is there after the next start."
            ));
        }
        if plan.ignored(step) {
            let memory = plan.limits.memory.map(iec);
            let memory = memory.map_or_else(String::new, |size| format!(" ({size})"));
            let mut warning = match name.as_str() {
                ARC_MAX => format!(
                    "ZFS ignores this {name} while it runs: it must have at least 64 MiB, more than the minimum in use, and less than the memory of the host{memory}."
                ),
                _ => format!(
                    "ZFS ignores this {name} while it runs: it must have at least 32 MiB and not more than the maximum in use."
                ),
            };
            // Measured. What ZFS does with the other ones at its start is not known.
            if name == ARC_MAX && step.value == Some(LEAST_ARC_MAX.to_string()) {
                warning += " After a restart, 64 MiB count if no minimum is set.";
            }
            warnings.push(warning);
        }
        if let Some(source) = step.overridden() {
            warnings.push(format!(
                "{} sets {name} after Zino's file, so the saved value will not count after a restart.",
                view::source(source)
            ));
        }
        if step.value.is_some() && step.next.as_ref().is_some_and(|next| next.source.is_none()) {
            warnings.push(format!(
                "Zino cannot tell what sets {name}, so the saved value may not count after a restart."
            ));
        }
    }
    warnings
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplyForm {
    plan: String,
}

pub(super) async fn apply<R: Runner, V: Verifier>(
    State(app): State<Arc<App<R, V>>>,
    session: WriteSession,
    ValidForm(form): ValidForm<ApplyForm>,
) -> Response {
    super::detached(async move { run(app, session, form).await.into_response() }).await
}

async fn run<R: Runner, V: Verifier>(
    app: Arc<App<R, V>>,
    session: WriteSession,
    form: ApplyForm,
) -> Result<Response, Response> {
    let visit = &session.visit;
    let ask = Ask {
        app: &app,
        session: &session,
        heading: "Plan not available".into(),
    };
    let reviewed: Reviewed = match app.parameter_plans.take(&form.plan, &session.token, "") {
        Taken::Ready(reviewed) => reviewed,
        Taken::Expired(_) => return review_draft(&app, &session, Some(Problem::Expired)).await,
        Taken::Missing | Taken::Unconfirmed(_) => return Err(ask.refuse(Problem::Missing).await),
    };
    let draft = app.parameters.wanted();
    if draft.is_empty() {
        return Err(ask.refuse(Problem::Missing).await);
    }
    if draft != reviewed.draft {
        return review_draft(&app, &session, Some(Problem::Changed(None))).await;
    }
    let (label, target) = ("change parameters", "ZFS module");
    let task = format!("{label}: {}", task(&reviewed.plan));
    let operation = app.hub.begin(&task, target, visit.name(), None);
    let mut applied =
        workflow::apply(&reviewed, &app.runner, &session.socket, visit.name(), None).await;
    let result = applied.result.as_ref();
    let (state, note) = problem::outcome(result, Kind::Parameters, target, app.start());
    operation.finish(state, note);
    if let Err(Problem::Changed(None)) = &applied.result {
        return review_draft(&app, &session, Some(Problem::Changed(None))).await;
    }
    let mut outcome = Outcome::host(format!("Done: {label}"));
    outcome.step = Some(Step::Result);
    if let Err(problem) = applied.result {
        outcome.heading = format!("Not done: {label}");
        if let Some(Payload::Refused(refused)) = applied.evidence.pop() {
            outcome.state_title = "Not accepted";
            outcome.state = refused;
        }
        return Err(app
            .refuse(visit, outcome, &problem, Kind::Parameters, "")
            .await);
    }
    app.parameters.applied(&reviewed.draft);
    let steps = &reviewed.plan.steps;
    outcome.message = Some(match steps.iter().any(|step| step.value.is_some()) {
        true => format!("The module took the values, and {OWN} holds them for the next start."),
        false => format!("The lines are gone from {OWN}. The running values stay until a restart."),
    });
    let warnings = doubtful(&reviewed.plan);
    outcome.warning = (!warnings.is_empty()).then(|| warnings.join(" "));
    let memory = reviewed.plan.limits.memory;
    outcome.state_title = "Changed";
    outcome.state = steps.iter().map(|step| replaced(step, memory)).collect();
    if steps.iter().any(|step| is_limit(&step.name))
        && let Ok(limits) = parameter::observe(&app.runner).await.limits
    {
        outcome.state.extend([
            format!("Maximum: {} in use", iec(limits.max)),
            format!("Minimum: {} in use", iec(limits.min)),
        ]);
    }
    Ok(app.outcome(visit, StatusCode::OK, outcome).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_is_a_size_or_a_share() {
        let memory = Some(6 << 30);
        for (text, mib) in [
            ("4", Some(4096)),
            ("0.5", Some(512)),
            ("4G", Some(4096)),
            ("4 GiB", Some(4096)),
            ("4gb", Some(4096)),
            ("0.5G", Some(512)),
            ("512M", Some(512)),
            ("1T", Some(1 << 20)),
            ("1048576B", Some(1)),
            ("50%", Some(3072)),
            ("50 %", Some(3072)),
            ("12.5%", Some(768)),
            ("0", Some(0)),
            ("0%", None),
            ("101%", None),
            ("%", None),
            ("1e3", None),
            ("G", None),
            ("4X", None),
            ("-1", None),
            ("9999999", None),
        ] {
            let bytes = mib.map(|mib: u64| mib << 20);
            assert_eq!(limit_bytes(text, memory).ok(), bytes, "{text}");
        }
        assert_eq!(limit_bytes("0.1G", None), Ok(107_374_182));
        assert!(limit_bytes("50%", None).unwrap_err().contains("is unknown"));
    }
}
