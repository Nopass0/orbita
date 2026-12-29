//! Own a complete, validated v5 layout without retaining a borrow into an
//! Arc. Code, its original bytes and the decoded v3 plan travel together.
use super::{checked, Image, Member};
use alloc::{sync::Arc, vec::Vec};
use core::ops::Range;

// v5 places the UTF-8 name directly before its file. The directory has
// checked both ranges in the same <=512 MiB buffer. Keep only the bounds,
// including for the 4096 possible resources, never copies of these strings.
struct Span {
    name: u32,
    start: u32,
    end: u32,
}

impl Span {
    fn new(member: Member<'_>) -> Self {
        Self {
            name: (member.bytes.start - member.name.len()) as u32,
            start: member.bytes.start as u32,
            end: member.bytes.end as u32,
        }
    }

    fn bytes(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }

    fn member<'a>(&self, source: &'a [u8]) -> Member<'a> {
        let name = &source[self.name as usize..self.start as usize];
        Member {
            name: core::str::from_utf8(name).expect("checked v5 name"),
            bytes: self.bytes(),
        }
    }
}

/// No constructor outside this module can pair a plan with a different
/// range or volume. A private copy loses this identity before any edit.
pub(crate) struct Code {
    volume: Arc<Vec<u8>>,
    span: Span,
    image: Image,
}

impl Code {
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.volume[self.span.bytes()]
    }

    pub(crate) fn image(&self) -> &Image {
        &self.image
    }

    pub(crate) fn name(&self) -> &str {
        #[cfg(all(feature = "source-dynamic", not(target_os = "orbita")))]
        if self.span.start == 0 {
            return super::LINKER;
        }
        self.span.member(&self.volume).name
    }

    // A standalone system file has no v5 directory. Its only possible
    // role is the interpreter, and it never selects a low-address root.
    #[cfg(all(feature = "source-dynamic", not(target_os = "orbita")))]
    pub(crate) fn system_linker(volume: Arc<Vec<u8>>) -> Result<Self, &'static str> {
        let image = super::desktop::read(&volume)?;
        if image.fixed.is_some() || image.interpreter.is_some() {
            return Err("invalid standalone command linker");
        }
        let end = u32::try_from(volume.len()).map_err(|_| "oversized command linker")?;
        Ok(Self { volume, span: Span { name: 0, start: 0, end }, image })
    }
}

pub(crate) struct Command {
    program: Arc<Code>,
    linker: Arc<Code>,
    helpers: Vec<Arc<Code>>,
    libraries: Vec<Span>,
    resources: Vec<Span>,
}

impl Command {
    pub(crate) fn new(volume: Arc<Vec<u8>>) -> Result<Self, &'static str> {
        let program = |member, image| Arc::new(Code {
            volume: volume.clone(),
            span: Span::new(member),
            image,
        });
        let mut helpers = Vec::new();
        let mut libraries = Vec::new();
        let (dir, main, linker) = checked(
            &volume,
            |file, image| helpers.push(program(file, image)),
            |file| libraries.push(Span::new(file)),
        )?;
        // Do not publish any part if validation of the last member fails.
        let resources = dir.resources().map(Span::new).collect();
        Ok(Self {
            program: program(dir.program, main),
            linker: program(dir.linker, linker),
            helpers,
            libraries,
            resources,
        })
    }

    pub(crate) fn volume(&self) -> &Arc<Vec<u8>> {
        &self.program.volume
    }

    pub(crate) fn fixed(&self) -> bool {
        self.program.image.fixed.is_some()
    }

    pub(crate) fn program(&self) -> &Arc<Code> {
        &self.program
    }

    pub(crate) fn linker(&self) -> &Arc<Code> {
        &self.linker
    }

    pub(crate) fn helpers(&self) -> &[Arc<Code>] {
        &self.helpers
    }

    pub(crate) fn libraries(&self) -> impl Iterator<Item = Member<'_>> {
        self.libraries.iter().map(|span| span.member(self.volume()))
    }

    pub(crate) fn resources(&self) -> impl Iterator<Item = Member<'_>> {
        self.resources.iter().map(|span| span.member(self.volume()))
    }
}
