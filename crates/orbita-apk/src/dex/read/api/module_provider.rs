//! Completely lower a field-free provider's direct super constructor
//! and a constant-return onCreate from the selected, authenticated DEX.
//! Nothing here creates a provider definition, authority or live object.
use super::*;
use alloc::vec;
const LIMIT: usize = 8192;

/// Counts for a checked pair of methods. An APK still needs the full
/// provider contract and all manifest checks before either method may run.
#[derive(Debug)]
pub struct ProviderCode {
    /// Local constructor method_id.
    pub init: u16,
    /// Local onCreate()Z method_id.
    pub create: u16,
    /// Total decoded operations in both complete methods.
    pub operations: usize,
    /// Size including entry gates, when the native backend is available.
    /// The temporary image is dropped without ever being mapped or entered.
    pub native_bytes: Option<usize>,
}

pub(super) fn check(
    symbols: &mut Symbols<'_, '_>,
    class: &DexClass,
    e: &ModuleClass,
    def: usize,
    reference: Option<usize>,
) -> Result<Option<ProviderCode>> {
    let d = symbols.d;
    if e.role != "Provider"
        || e.parent != PROVIDER
        || !matches!(e.access, 1 | 0x11)
        || class.static_fields != 0
        || class.instance_fields != 0
        || !class.interfaces.is_empty()
        || d.word(def + 28)? != 0
        || class
            .methods
            .iter()
            .any(|m| m.name == "<clinit>" || (m.name == "<init>" && m.signature != "()V"))
    {
        return Ok(None);
    }
    let (Some(init), Some(create)) = (
        class.method("<init>", "()V"),
        class.method("onCreate", "()Z"),
    ) else {
        return Ok(None);
    };
    if init.code_units != 4 || create.code_units != 2 {
        return Ok(None);
    }
    let constructor = init.code_offset.ok_or(Bad)?;
    let start = create.code_offset.ok_or(Bad)?;
    // Only the exact no-effects shape is eligible for this materialization.
    // Other shapes remain ordinary unlinked declarations in the report.
    if !matches!(d.u16(constructor + 16)?, 0x1070 | 0x0176)
        || d.u16(constructor + 22)? != 0x000e
        || d.u16(start + 16)? & 255 != 0x12
        || d.u16(start + 18)? & 255 != 0x0f
    {
        return Ok(None);
    }
    if constructor < start + 20 && start < constructor + 24 {
        return Err(Bad);
    }
    let id = reference.ok_or(Bad)?;
    if d.u16(constructor + 18)? != id {
        return Err(Bad);
    }
    constructors::check_super(symbols, constructor, d.u16(constructor)?, PROVIDER)?;
    let row = symbols.methods.at(id)?;
    let (name, proto) = symbols.signature(row)?;
    let signature = d.u16(row + 2)?;
    if d.u16(row)? != e.parent_type || name != "<init>" || proto.descriptor != "()V" {
        return Err(Bad);
    }
    // Retain the original DEX indices, including the imported method id.
    // No slot beyond this one has an implementation in the projection.
    if [id, signature, e.type_id, e.parent_type]
        .into_iter()
        .any(|n| n >= LIMIT)
    {
        return Ok(None);
    }
    let mut refs: Vec<_> = (0..=id)
        .map(|_| Ref {
            class: usize::MAX,
            name: usize::MAX,
            signature: usize::MAX,
        })
        .collect();
    let mut targets = vec![
        Target {
            call: Call::Initializer,
            argc: 0,
            is_static: false,
            returns: false
        };
        id + 1
    ];
    refs[id] = Ref {
        class: e.parent_type,
        name: d.word(row + 4)?,
        signature,
    };
    targets[id] = Target::framework(PROVIDER, false, &name, &proto)?;
    let mut types = vec![""; e.type_id.max(e.parent_type) + 1];
    types[e.type_id] = &e.owner;
    types[e.parent_type] = PROVIDER;
    let widths = vec![Widths::default(); signature + 1];

    let mut lower = |method: &DexMethod| -> Result<Method> {
        let at = method.code_offset.ok_or(Bad)?;
        let registers = d.u16(at)?;
        let outs = d.u16(at + 4)?;
        let method_id = usize::from(method.id);
        let row = symbols.methods.at(method_id)?;
        let (name, proto) = symbols.signature(row)?;
        if d.u16(row)? != e.type_id
            || name != method.name
            || proto.descriptor != method.signature
            || proto.count != 0
            || !(1..=MAX_REGISTERS).contains(&registers)
            || d.u16(at + 2)? != 1
            || outs != usize::from(method.direct)
            || d.u16(at + 6)? != 0
        {
            return Err(Bad);
        }
        let words = d.at(at + 16, method.code_units * 2)?;
        let (ops, guard) = code::Compiler {
            owner: e.type_id,
            application: None,
            listeners: &Default::default(),
            instances: &Default::default(),
            method: method_id,
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &refs,
            field_owners: &[],
            inherited: None,
            words,
            registers: registers as u8,
            outs: outs as u8,
            types: &types,
            targets: &targets,
            fields: &[],
            strings: &[],
            returns: proto.descriptor == "()Z",
            wide_return: false,
            widths: &widths,
        }
        .compile(None)?;
        if guard.is_some() {
            return Err(Bad);
        }
        provider::check_entry(method, &proto, registers, words, &ops)?;
        Ok(Method {
            guard,
            registers: registers as u8,
            params: 1,
            pairs: 0,
            ops,
        })
    };
    let a = lower(init)?;
    let b = lower(create)?;
    let operations = a.ops.len() + b.ops.len();
    #[cfg(any(
        test,
        target_os = "uefi",
        all(target_os = "none", target_arch = "aarch64")
    ))]
    let native_bytes = Some(measure(a, b)?);
    #[cfg(not(any(
        test,
        target_os = "uefi",
        all(target_os = "none", target_arch = "aarch64")
    )))]
    let native_bytes = None;
    Ok(Some(ProviderCode {
        init: init.id,
        create: create.id,
        operations,
        native_bytes,
    }))
}

#[cfg(any(
    test,
    target_os = "uefi",
    all(target_os = "none", target_arch = "aarch64")
))]
fn measure(init: Method, create: Method) -> Result<usize> {
    let methods = [Some(init), Some(create)];
    let image = crate::native::Image::compile(&methods)?;
    let size = image.code().len();
    #[cfg(all(test, any(unix, windows)))]
    {
        extern crate std;
        assert_eq!(image.starts.load(core::sync::atomic::Ordering::Relaxed), 0);
        let [Some(init), Some(create)] = methods else {
            return Err(Bad);
        };
        let a = crate::native::method_sizes(init, vec![true, true]);
        let b = crate::native::method_sizes(create, vec![false, true]);
        std::println!(
            "Provider constructors/onCreate without entry x86_64/aarch64 {a:?} {b:?}, image {size} bytes"
        );
    }
    Ok(size)
}
