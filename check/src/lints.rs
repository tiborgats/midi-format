//! Shows that no lint that keeps crashes out is lifted where it may not be, that `src/` has no form
//! that the other checks cannot see, that each loop says why it ends, and that the crate also
//! compiles without `alloc`.

use crate::{
    Outcome,
    compile::{
        Folder, check_without_alloc, clippy, clippy_without_features, project, read, sources,
    },
    source,
};

/// The only file that may use the calls that take memory.
const MAY_LIFT: &str = "src/mem.rs";
/// The only file that may use `as`, and only where no bit is lost.
const MAY_WIDEN: &str = "src/value.rs";

pub fn check() -> Result<Outcome, String> {
    let folder = Folder::new("lints")?;
    let (mut faults, mut plains, mut loops) = (Vec::new(), Vec::new(), 0);
    let files = sources(&project().join("src/lib.rs"), folder.path())?;
    for file in &files {
        let (name, text) = (source::short(file), read(file)?);
        if !name.starts_with("src/") {
            faults.push(format!(
                "{name} is compiled into the crate, but does not stand in src/"
            ));
        }
        faults.extend(
            source::refused_forms(&text)
                .into_iter()
                .map(|(line, why)| format!("{name}:{line}: {why}")),
        );
        let (told, silent) = source::loops_without_end(&text);
        loops += told;
        faults.extend(
            silent
                .into_iter()
                .map(|(line, why)| format!("{name}:{line}: {why}")),
        );
        plains.push(source::plain(&text));
    }
    faults.extend(source::types_in_themselves(&plains));
    let refusals = clippy(project())?;
    let (lifted, refused): (Vec<_>, Vec<_>) = refusals
        .iter()
        .partition(|refusal| may_lift(&format!("src/{}", refusal.file), &refusal.lint));
    faults.extend(refused.iter().map(|refusal| {
        format!(
            "src/{}:{}: refused by {}",
            refusal.file, refusal.line, refusal.lint
        )
    }));
    let no_alloc = clippy_without_features(project())?;
    for refusal in no_alloc
        .iter()
        .filter(|refusal| !may_lift(&format!("src/{}", refusal.file), &refusal.lint))
    {
        faults.push(format!(
            "without `alloc`, src/{}:{}: refused by {}",
            refusal.file, refusal.line, refusal.lint
        ));
    }
    faults.extend(
        check_without_alloc(project())
            .err()
            .map(|told| format!("without `alloc`: {told}")),
    );
    let summary = format!(
        "{} files, clean without `alloc` too; {} places where src/mem.rs and src/value.rs lift a lint; {loops} loops say why they end",
        files.len(),
        lifted.len()
    );
    Ok(Outcome {
        summary,
        faults,
        notes: Vec::new(),
    })
}

/// Whether a file may do what a lint tells.
pub fn may_lift(file: &str, lint: &str) -> bool {
    file == MAY_LIFT && lint == "clippy::disallowed_methods"
        || file == MAY_WIDEN && lint == "clippy::as_conversions"
}
