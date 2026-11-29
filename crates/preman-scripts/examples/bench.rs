//! `cargo run --release --example bench`: the numbers in `rust/handoff/wave-3b-scripts.md`.
//! With a script argument it runs that script once and prints what it produced instead.

use std::time::{Duration, Instant};

use core_errors_rs::PremanError;
use core_scripts_rs::live::{LiveBody, LiveRequest, Url};
use core_scripts_rs::modules::SANDBOX_PACKAGES;
use core_scripts_rs::{Sandbox, ScriptOutcome, ScriptRun};
use core_vars_rs::port::interpolate::DynamicSource;
use core_vars_rs::port::store::VariableStore;

const ROUNDS: u32 = 1000;
const COLD_ROUNDS: u32 = 20;
const TRIVIAL: &str = "pm.environment.set('a', 1);";
const TYPICAL: &str = "const body = { id: pm.variables.get('id') };\nconsole.log(JSON.stringify(body));\npm.test('ok', () => pm.expect(body.id).to.equal('42'));";

fn request() -> Result<LiveRequest, PremanError> {
    Ok(LiveRequest::http(
        Url::parse("http://host/pay", vec![])?,
        "POST",
        vec![],
        LiveBody::new(None, "", vec![]),
    ))
}

fn run(sandbox: &mut Sandbox, code: &str) -> Result<ScriptOutcome, PremanError> {
    let mut store = VariableStore::default();
    store.set(core_vars_rs::port::store::Scope::Environment, "id", "42");
    let mut request = request()?;
    sandbox.run(ScriptRun::new(
        code,
        &mut store,
        &mut request,
        "Bench",
        "beforeRequest",
    ))
}

fn per_round(total: Duration, rounds: u32) -> String {
    format!("{:.3}ms", total.as_secs_f64() * 1000.0 / f64::from(rounds))
}

fn main() -> Result<(), PremanError> {
    if let Some(code) = std::env::args().nth(1) {
        let outcome = run(&mut Sandbox::new()?, &code)?;
        for line in outcome.logs {
            println!("{}: {}", line.level, line.text);
        }
        for test in outcome.tests {
            println!(
                "test {}: {} {:?}",
                test.status.as_str(),
                test.name,
                test.error
            );
        }
        return Ok(());
    }

    let started = Instant::now();
    for _ in 0..COLD_ROUNDS {
        Sandbox::new()?;
    }
    println!(
        "Sandbox::new             {}",
        per_round(started.elapsed(), COLD_ROUNDS)
    );

    let started = Instant::now();
    for _ in 0..COLD_ROUNDS {
        run(&mut Sandbox::new()?, TRIVIAL)?;
    }
    println!(
        "new + first trivial run  {}",
        per_round(started.elapsed(), COLD_ROUNDS)
    );

    let started = Instant::now();
    for _ in 0..COLD_ROUNDS {
        run(&mut Sandbox::new()?, TYPICAL)?;
    }
    println!(
        "new + first chai run     {}",
        per_round(started.elapsed(), COLD_ROUNDS)
    );

    let mut sandbox = Sandbox::new()?;
    run(&mut sandbox, TYPICAL)?;
    for (label, code) in [("trivial", TRIVIAL), ("typical", TYPICAL)] {
        let started = Instant::now();
        for _ in 0..ROUNDS {
            run(&mut sandbox, code)?;
        }
        println!(
            "warm {label:<8}         {}",
            per_round(started.elapsed(), ROUNDS)
        );
    }

    for name in SANDBOX_PACKAGES {
        let mut sandbox = Sandbox::new()?;
        run(&mut sandbox, TRIVIAL)?;
        let started = Instant::now();
        run(&mut sandbox, &format!("require({name:?});"))?;
        println!("require {name:<18} {}", per_round(started.elapsed(), 1));
    }

    let started = Instant::now();
    let mut faker = core_scripts_rs::faker::FakerSource::new(None);
    faker.generate("$randomFirstName")?;
    println!(
        "faker first value        {}",
        per_round(started.elapsed(), 1)
    );
    let started = Instant::now();
    for _ in 0..ROUNDS {
        faker.generate("$randomFirstName")?;
    }
    println!(
        "faker warm value         {}",
        per_round(started.elapsed(), ROUNDS)
    );
    Ok(())
}
