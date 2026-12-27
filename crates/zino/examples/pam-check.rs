//! Lab probe for the PAM binding: verify one password line from stdin as the invoking account.
//! Prints only the outcome, never the input.

use std::io::stdin;
use std::process::ExitCode;

use zino_system::accounts::invoking_account;
use zino_system::pam::{Password, verify};

fn main() -> ExitCode {
    let account = match invoking_account() {
        Ok(account) => account,
        Err(error) => {
            println!("account:{error:?}");
            return ExitCode::FAILURE;
        }
    };
    let mut line = String::new();
    if stdin().read_line(&mut line).is_err() {
        println!("stdin");
        return ExitCode::FAILURE;
    }
    if line.ends_with('\n') {
        line.pop();
    }
    match verify(&account.name, Password::from(line)) {
        Ok(()) => {
            println!("ok");
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("{error:?}");
            ExitCode::FAILURE
        }
    }
}
