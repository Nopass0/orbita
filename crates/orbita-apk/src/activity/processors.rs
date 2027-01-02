//! Runtime.getRuntime returns the process identity. The processor count
//! is sampled on the subsequent virtual call, after checking its receiver.
use super::*;
use core::num::NonZeroU32;

pub(super) fn service(
    target: Call,
    params: &[Value],
    read: impl FnOnce() -> Option<NonZeroU32>,
) -> Result<Value> {
    match (target, params) {
        (Call::GetRuntime, []) => Ok(Value::JavaRuntime),
        (Call::AvailableProcessors, [Value::JavaRuntime]) => {
            let n = read().ok_or(Error::Framework)?.get();
            Ok(Value::Int(i32::try_from(n).map_err(|_| Bad)?))
        }
        _ => Err(Bad),
    }
}

impl Budget {
    pub(super) fn runtime_call(&self, target: Call, params: &[Value]) -> Result<Value> {
        service(target, params, || {
            #[cfg(any(
                test,
                target_os = "uefi",
                all(target_os = "none", target_arch = "aarch64")
            ))]
            {
                self.executor
                    .as_deref()
                    .and_then(|e| e.available_processors())
            }
            #[cfg(not(any(
                test,
                target_os = "uefi",
                all(target_os = "none", target_arch = "aarch64")
            )))]
            {
                None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn processors_are_read_on_each_virtual_call_only_for_the_runtime() {
        let target = Call::AvailableProcessors;
        let receiver = service(Call::GetRuntime, &[], || panic!()).unwrap();
        for n in [1, 4, 2, 1] {
            assert_eq!(
                service(target, &[receiver], || NonZeroU32::new(n)),
                Ok(Value::Int(n as i32))
            );
        }
        for args in [
            &[][..],
            &[Value::Application],
            &[Value::Int(0)],
            &[receiver, receiver],
        ] {
            assert!(service(target, args, || panic!()).is_err());
        }
        assert!(service(Call::GetRuntime, &[receiver], || panic!()).is_err());
        assert!(service(target, &[receiver], || None).is_err());
        assert!(service(target, &[receiver], || NonZeroU32::new(u32::MAX)).is_err());
    }
}
