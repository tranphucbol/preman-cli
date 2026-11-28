//! `{{$random...}}` values from faker-js, run in QuickJS: one answer to the open question of
//! how Rust produces them (MAP: faker). It is only a [`DynamicSource`], so another answer swaps
//! this file and nothing that resolves variables changes.
//!
//! The bundle is `vars/dynamic/index.ts` itself, so the generator tables, their names and their
//! errors are the TypeScript's. It gets its own runtime, started on the first value asked for.

use core_errors_rs::PremanError;
use core_vars_rs::port::interpolate::DynamicSource;
use rquickjs::{
    CatchResultExt, CaughtError, Context, Function, Object, Persistent, Runtime, Value,
};

use crate::modules::DYNAMIC_SOURCE;
use crate::sandbox::{boot, eval_options, local_time_zone_hook, random_bytes_hook};

/// `SEED_ENV_VAR`: an integer here makes every run draw the same values.
pub const SEED_ENV_VAR: &str = "PREMAN_FAKER_SEED";

struct Engine {
    generate: Option<Persistent<Function<'static>>>,
    context: Context,
    _runtime: Runtime,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.generate.take();
    }
}

/// `generateDynamicValue`, backed by the bundled faker.
pub struct FakerSource {
    seed: Option<String>,
    engine: Option<Engine>,
}

impl FakerSource {
    /// `seed` is what `PREMAN_FAKER_SEED` would hold; the TypeScript ignores a non-integer.
    pub fn new(seed: Option<String>) -> Self {
        Self { seed, engine: None }
    }

    /// Seeded from `PREMAN_FAKER_SEED`, as `faker.ts` is.
    pub fn from_env() -> Self {
        Self::new(std::env::var(SEED_ENV_VAR).ok())
    }

    fn start(&self) -> Result<Engine, PremanError> {
        let fail = |e: String| PremanError::new(format!("the faker engine could not start: {e}"));
        let runtime = Runtime::new().map_err(|e| fail(e.to_string()))?;
        let context = Context::full(&runtime).map_err(|e| fail(e.to_string()))?;
        let generate = context.with(|ctx| {
            let made = (|| {
                let host = Object::new(ctx.clone())?;
                host.set("randomBytes", random_bytes_hook(&ctx)?)?;
                host.set("localTimeZone", local_time_zone_hook(&ctx)?)?;
                let internals = boot(&ctx, host)?;
                let factory: Function =
                    ctx.eval_with_options(DYNAMIC_SOURCE, eval_options("sandbox:dynamic".into()))?;
                let env = Object::new(ctx.clone())?;
                if let Some(seed) = &self.seed {
                    env.set(SEED_ENV_VAR, seed.as_str())?;
                }
                let instantiate: Function = internals.get("instantiate")?;
                let exports: Object = instantiate.call((factory, env))?;
                let generate: Function = exports.get("generateDynamicValue")?;
                Ok(Persistent::save(&ctx, generate))
            })();
            made.catch(&ctx).map_err(|e| fail(e.to_string()))
        })?;
        Ok(Engine {
            generate: Some(generate),
            context,
            _runtime: runtime,
        })
    }
}

impl DynamicSource for FakerSource {
    fn generate(&mut self, name: &str) -> Result<String, PremanError> {
        if self.engine.is_none() {
            self.engine = Some(self.start()?);
        }
        let Some(engine) = &self.engine else {
            return Err(PremanError::new("the faker engine is gone"));
        };
        let Some(saved) = engine.generate.clone() else {
            return Err(PremanError::new("the faker engine is gone"));
        };
        engine.context.with(|ctx| {
            let result = saved
                .restore(&ctx)
                .and_then(|f| f.call::<_, String>((name,)));
            result.catch(&ctx).map_err(|caught| match caught {
                CaughtError::Exception(e) => {
                    let details: Vec<String> =
                        e.get::<_, Vec<String>>("details").unwrap_or_default();
                    PremanError::new(e.message().unwrap_or_default()).with_details(details)
                }
                CaughtError::Value(v) => PremanError::new(value_text(v)),
                CaughtError::Error(e) => PremanError::new(e.to_string()),
            })
        })
    }
}

fn value_text(value: Value<'_>) -> String {
    value
        .as_string()
        .and_then(|s| s.to_string().ok())
        .unwrap_or_else(|| "faker threw a non-error value".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_seed_when_generated_twice_then_same_values() {
        let mut first = FakerSource::new(Some("42".into()));
        let mut second = FakerSource::new(Some("42".into()));
        for name in ["$randomFirstName", "$randomEmail", "$randomInt"] {
            let a = first.generate(name).unwrap();
            assert!(!a.is_empty(), "{name}");
            if name != "$randomInt" {
                assert_eq!(a, second.generate(name).unwrap(), "{name}");
            }
        }
    }

    #[test]
    fn given_guid_when_generated_then_uuid_shape() {
        let value = FakerSource::new(None).generate("$guid").unwrap();
        assert_eq!(value.len(), 36);
        assert_eq!(value.as_bytes()[14], b'4');
    }

    #[test]
    fn given_unknown_name_when_generated_then_typescript_error() {
        let error = FakerSource::new(None).generate("$randomNope").unwrap_err();
        assert_eq!(
            error.message,
            "unsupported dynamic variable {{$randomNope}}"
        );
    }
}
