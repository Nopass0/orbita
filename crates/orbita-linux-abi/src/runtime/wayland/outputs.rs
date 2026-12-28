//! The private desktop has one fixed output at scale 1. Both protocols
//! describe that same output, independently of the size of any window.
use super::{Client, Object, REFRESH_HZ, Result, Text, Word, event};

const NAME: &str = "ORBITA-1";
const DESCRIPTION: &str = "Orbita Desktop";

impl Client {
    fn output_mode(&self) -> (u32, u32, u32, u32) {
        if self.client_frame {
            (1920, 1080, 508, 286)
        } else {
            (1280, 720, 339, 191)
        }
    }

    pub(super) fn bind_output(&mut self, id: u32, version: u32) -> Result<()> {
        self.create(id, Object::Output(version))?;
        let (width, height, mm_w, mm_h) = self.output_mode();
        event(
            &mut self.output,
            id,
            0,
            &[
                Word(0),
                Word(0),
                Word(mm_w),
                Word(mm_h),
                Word(0),
                Text("Orbita"),
                Text("Desktop"),
                Word(0),
            ],
        )?;
        event(
            &mut self.output,
            id,
            1,
            &[Word(3), Word(width), Word(height), Word(REFRESH_HZ * 1_000)],
        )?;
        if version >= 2 {
            event(&mut self.output, id, 3, &[Word(1)])?;
            if version >= 4 {
                event(&mut self.output, id, 4, &[Text(NAME)])?;
                event(&mut self.output, id, 5, &[Text(DESCRIPTION)])?;
            }
            event(&mut self.output, id, 2, &[])?;
        }
        // A toolkit can bind the output after a window was mapped, or
        // bind it again after release. Only the new binding needs enter.
        for (&base, object) in &self.objects {
            if matches!(object, Object::Surface(s) if s.owner.is_some()) {
                event(&mut self.output, base, 0, &[Word(id)])?;
            }
        }
        Ok(())
    }

    pub(super) fn get_xdg_output(&mut self, version: u32, id: u32, output: u32) -> Result<()> {
        let Some(&Object::Output(core_version)) = self.objects.get(&output) else {
            return Err("unknown xdg output");
        };
        self.create(id, Object::XdgOutput)?;
        let (width, height, _, _) = self.output_mode();
        event(&mut self.output, id, 0, &[Word(0), Word(0)])?;
        event(&mut self.output, id, 1, &[Word(width), Word(height)])?;
        if version >= 2 {
            event(&mut self.output, id, 3, &[Text(NAME)])?;
            event(&mut self.output, id, 4, &[Text(DESCRIPTION)])?;
        }
        // xdg-output v3 synchronizes properties on the corresponding
        // wl_output. A v1 wl_output has no done event of its own.
        let done = if version >= 3 && core_version >= 2 {
            output
        } else {
            id
        };
        event(&mut self.output, done, 2, &[])
    }

    pub(super) fn surface_outputs(&mut self, base: u32, entering: bool) -> Result<()> {
        // Query live resources rather than remembering recyclable object IDs.
        let opcode = if entering { 0 } else { 1 };
        for (&output, object) in &self.objects {
            if matches!(object, Object::Output(_)) {
                event(&mut self.output, base, opcode, &[Word(output)])?;
            }
        }
        Ok(())
    }
}
