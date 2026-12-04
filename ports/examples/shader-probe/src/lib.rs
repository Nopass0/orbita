#![no_std]
//! CPU-side check of upstream shader tooling and texture descriptors.

extern crate alloc;

/// Stage at which the shader fixture failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderError {
    /// Module validation failed.
    Validate,
    /// SPIR-V generation or its header check failed.
    Spirv,
}

/// Builds a minimal compute shader in Naga IR and returns its SPIR-V word count.
///
/// # Errors
/// Returns the stage that failed if the workgroup size or IR cannot produce SPIR-V.
pub fn compile_shader(workgroup_size: [u32; 3]) -> Result<usize, ShaderError> {
    let mut module = naga::Module::default();
    module.entry_points.push(naga::EntryPoint {
        name: alloc::string::String::from("probe"),
        stage: naga::ShaderStage::Compute,
        early_depth_test: None,
        workgroup_size,
        workgroup_size_overrides: None,
        function: naga::Function::default(),
        mesh_info: None,
        task_payload: None,
        incoming_ray_payload: None,
    });
    emit_spirv(&module)
}

fn emit_spirv(module: &naga::Module) -> Result<usize, ShaderError> {
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(module)
    .map_err(|_| ShaderError::Validate)?;
    let words = naga::back::spv::write_vec(module, &info, &Default::default(), None)
        .map_err(|_| ShaderError::Spirv)?;
    if words.first() == Some(&0x0723_0203) && words.len() > 5 {
        Ok(words.len())
    } else {
        Err(ShaderError::Spirv)
    }
}

/// Returns the copy size in bytes of one color block in upstream wgpu-types.
pub fn rgba8_bytes() -> Option<u32> {
    wgpu_types::TextureFormat::Rgba8Unorm.block_copy_size(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_shader_to_spirv() {
        assert!(compile_shader([1, 1, 1]).unwrap() > 5);
    }

    #[test]
    fn rejects_invalid_shader() {
        assert_eq!(compile_shader([0, 1, 1]), Err(ShaderError::Validate));
    }

    #[test]
    fn parses_and_compiles_wgsl_on_host() {
        let module = naga::front::wgsl::parse_str("@compute @workgroup_size(1) fn probe() {}")
            .expect("valid WGSL shader");
        assert!(emit_spirv(&module).unwrap() > 5);
        assert!(naga::front::wgsl::parse_str("@compute fn probe() { let x = missing; }").is_err());
    }

    #[test]
    fn checks_texture_descriptor() {
        assert_eq!(rgba8_bytes(), Some(4));
    }
}
