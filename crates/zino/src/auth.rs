//! `zino auth`: what a person at the host does about signing in, and what `serve` reads at its start.

use std::path::Path;
use std::process::ExitCode;

use zino_core::config::HOST_FILE;
use zino_core::config::sign_in::SignIn;
use zino_system::fetch::CURL;
use zino_system::{credential, settings};
use zino_web::oidc::{Curl, SignIns};

use crate::runtime;

/// How people sign in, with every mistake on `stderr`. A file that cannot be read lets nobody in.
fn read(path: &Path) -> (SignIn, bool) {
    let found = match settings::read_host(path) {
        Ok(found) => SignIn::read(&found.text),
        Err(error) => {
            eprintln!("zino: cannot read {}: {error}", path.display());
            return (SignIn::closed(), false);
        }
    };
    for problem in &found.problems {
        let line = problem
            .line
            .map(|line| format!(":{line}"))
            .unwrap_or_default();
        eprintln!("zino: {}{line}: {}", path.display(), problem.text);
    }
    let right = found.problems.is_empty();
    (found, right)
}

/// How people sign in to the installed service, and a line about it.
pub(crate) fn sign_ins() -> (SignIns, String) {
    let (found, _) = read(Path::new(HOST_FILE));
    let accounts = found
        .linux_accounts
        .then(|| "Linux accounts through the helper".to_owned());
    let providers = found
        .providers
        .iter()
        .map(|one| format!("{} at {}", one.label, one.issuer));
    let ways: Vec<_> = accounts.into_iter().chain(providers).collect();
    let line = match ways.is_empty() {
        true => format!("nobody, see {HOST_FILE}"),
        false => ways.join(", "),
    };
    (
        SignIns::new(found, Curl(CURL.into()), credential::directory()),
        line,
    )
}

/// Try the settings in `path` before `serve` uses them.
pub(crate) fn test(path: &str) -> ExitCode {
    let (found, mut right) = read(Path::new(path));
    println!(
        "Accounts   {}",
        if found.linux_accounts {
            "may sign in"
        } else {
            "excluded"
        }
    );
    if found.providers.is_empty() {
        println!("Provider   none");
    }
    let names: Vec<_> = found.providers.iter().map(|one| one.name.clone()).collect();
    let sign_ins = SignIns::new(found, Curl(CURL.into()), credential::directory());
    let runtime = match runtime() {
        Ok(runtime) => runtime,
        Err(code) => return code,
    };
    for name in names {
        println!("\n{name}");
        for (what, result) in runtime.block_on(sign_ins.test(&name)) {
            right &= result.is_ok();
            match result {
                Ok(text) => println!("{what:<10} {text}"),
                Err(why) => println!("{what:<10} FAILED: {why}"),
            }
        }
        println!("Callback   allow ADDRESS-OF-ZINO/login/{name}/callback at the provider");
    }
    match right {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}
