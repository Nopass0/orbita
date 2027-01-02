//! Resolve D8's two spellings of inherited instance fields. A reference
//! may name the defining base (super.x) or a subclass (this.x). Both use
//! the declaration's slot in this Activity, never a second per-DEX copy.
use super::*;
use inheritance::{MAX_BASES, namespace};

type Key<'a> = (&'a str, &'a str, &'a str);

#[derive(Clone, Copy)]
struct Member {
    slot: u16,
    kind: Field,
    visibility: usize,
}

#[derive(Default)]
pub(super) struct Catalog<'a> {
    // Only verified APK-local Activity chains participate.
    classes: BTreeMap<&'a str, (&'a str, bool)>,
    members: BTreeMap<Key<'a>, Member>,
}

struct Binding<'a> {
    qualifier: &'a str,
    declaring: &'a str,
    member: Member,
    read: u8,
}

#[derive(Default)]
pub(super) struct Bindings<'a>(BTreeMap<u16, Binding<'a>>);

impl Bindings<'_> {
    pub fn public_context(&self, field: u16) -> bool {
        self.0.get(&field).is_some_and(|b| {
            b.member.kind == Field::ApplicationSlot(SlotType::Context) && b.member.visibility == 1
        })
    }

    pub fn slot(&self, local: u16, offset: u16) -> u16 {
        self.0.get(&local).map_or(local + offset, |b| b.member.slot)
    }
}

impl Tables<'_> {
    // The index always comes from the current unit's checked field_ids.
    fn field_key(&self, i: usize) -> Result<Key<'_>> {
        let at = self.d.word(84)? + 8 * i;
        let owner = self.class(self.d.u16(at)?)?;
        let ty = self.class(self.d.u16(at + 2)?)?;
        let name = self.strings.get(self.d.word(at + 4)?).ok_or(Bad)?;
        Ok((owner, name, ty))
    }
}

impl<'a> Catalog<'a> {
    pub fn declare(
        &mut self,
        unit: &'a Tables<'_>,
        syms: &classes::Symbols,
        base: usize,
    ) -> Result<()> {
        for (&id, &(parent, public)) in &syms.lineage.next {
            let owner = unit.class(id)?;
            self.classes.insert(owner, (unit.class(parent)?, public));
        }
        for (i, &kind) in syms.fields.iter().enumerate() {
            let Some(kind) = kind else { continue };
            let public = match kind {
                Field::ApplicationNumber(_, public)
                | Field::ApplicationHandler(public)
                | Field::Settings(_, public) => public,
                Field::ApplicationSlot(SlotType::Context) if syms.public_contexts.contains(&i) => {
                    true
                }
                _ => continue,
            };
            let key = unit.field_key(i)?;
            // Local Context references supported before settings holders
            // have no callback spelling requirement. Keep them local.
            if matches!(kind, Field::ApplicationSlot(_)) && !callback_name(key.1) {
                continue;
            }
            if !callback_name(key.1)
                || self
                    .members
                    .insert(
                        key,
                        Member {
                            slot: u16::try_from(base + i).map_err(|_| Bad)?,
                            kind,
                            visibility: if public { 1 } else { 2 },
                        },
                    )
                    .is_some()
            {
                return Err(Bad);
            }
        }
        for (&i, &visibility) in &syms.base_fields {
            let key @ (_, name, _) = unit.field_key(i)?;
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
            {
                return Err(Error::Framework);
            }
            let member = Member {
                slot: u16::try_from(base + i).map_err(|_| Bad)?,
                kind: syms.fields[i].ok_or(Bad)?,
                visibility,
            };
            if self.members.insert(key, member).is_some() {
                return Err(Bad);
            }
        }
        Ok(())
    }

    pub(super) fn has_application_values(&self) -> bool {
        self.members.values().any(|m| {
            matches!(
                m.kind,
                Field::ApplicationNumber(..) | Field::ApplicationHandler(_)
            )
        })
    }

    // Both field resolution and lifecycle dispatch use only the APK-local
    // edges checked by Hierarchy. Keep one graph across all the DEX units.
    pub(super) fn parent(&self, owner: &str) -> Option<&'a str> {
        self.classes.get(owner).map(|&(parent, _)| parent)
    }

    fn lookup<'b>(&'b self, (qualifier, name, ty): Key<'b>) -> Result<Binding<'b>> {
        let mut declaring = qualifier;
        for _ in 0..=MAX_BASES {
            if let Some(&member) = self.members.get(&(declaring, name, ty)) {
                let read = match (member.kind, ty) {
                    (Field::Int, "I") | (Field::Float, "F") => 0x52,
                    (Field::Int, "Z") => 0x55,
                    (Field::String | Field::View, _) => 0x54,
                    _ => return Err(Bad),
                };
                return Ok(Binding {
                    qualifier,
                    declaring,
                    member,
                    read,
                });
            }
            declaring = self.classes.get(declaring).ok_or(Error::Framework)?.0;
        }
        Err(Error::Framework)
    }

    pub fn bind<'b>(
        &'b self,
        unit: &'b Tables<'_>,
        i: usize,
        field: Option<Field>,
        base: usize,
        bindings: &mut Bindings<'b>,
    ) -> Result<Option<Field>> {
        if self.members.is_empty() {
            return Ok(field);
        }
        let key = unit.field_key(i)?;
        // An Application field must name its declaring class directly.
        // Do not search a hierarchy or let an unbound alias obtain a slot.
        if let Some(&member) = self.members.get(&key)
            && let Some(read) = match member.kind {
                Field::ApplicationNumber(kind, _) => Some(kind.read()),
                Field::Settings(kind, _) => Some(kind.read()),
                Field::ApplicationSlot(SlotType::Context) | Field::ApplicationHandler(_) => {
                    Some(0x62)
                }
                _ => None,
            }
        {
            let slot = usize::from(member.slot);
            if field.is_some() {
                if slot != base + i || field != Some(member.kind) {
                    return Err(Bad);
                }
            } else if member.visibility != 1 || (base..base + unit.d.word(80)?).contains(&slot) {
                return Err(Error::Framework);
            }
            bindings.0.insert(
                u16::try_from(i).map_err(|_| Bad)?,
                Binding {
                    qualifier: key.0,
                    declaring: key.0,
                    member,
                    read,
                },
            );
            return Ok(Some(member.kind));
        }
        // A leaf declaration shadows its base. An unresolved reference to
        // a resource holder is handled separately by the resource linker.
        if !self.classes.contains_key(key.0)
            || (field.is_some() && !self.members.contains_key(&key))
        {
            return Ok(field);
        }
        let binding = self.lookup(key)?;
        let slot = usize::from(binding.member.slot);
        if (field.is_some() && (slot != base + i || field != Some(binding.member.kind)))
            || (field.is_none()
                && binding.declaring == key.0
                && (base..base + unit.d.word(80)?).contains(&slot))
        {
            return Err(Bad);
        }
        let kind = binding.member.kind;
        bindings
            .0
            .insert(u16::try_from(i).map_err(|_| Bad)?, binding);
        Ok(Some(kind))
    }

    pub fn access<'b>(&'b self, bindings: &'b Bindings<'b>, caller: Option<&'b str>) -> Access<'b> {
        Access {
            catalog: self,
            bindings,
            caller,
        }
    }
}

pub(in crate::dex) struct Access<'a> {
    catalog: &'a Catalog<'a>,
    bindings: &'a Bindings<'a>,
    caller: Option<&'a str>,
}

impl Access<'_> {
    pub(in crate::dex) fn direct_parent(&self, owner: &str) -> bool {
        self.caller.and_then(|caller| self.catalog.parent(caller)) == Some(owner)
    }

    pub(in crate::dex) fn check(&self, field: u16, opcode: u8) -> Result<bool> {
        let Some(binding) = self.bindings.0.get(&field) else {
            return Ok(false);
        };
        // The six permitted iget/iput forms are exactly seven apart.
        let caller = self.caller.ok_or(Error::Framework)?;
        let classes = &self.catalog.classes;
        let (_, public) = *classes.get(binding.qualifier).ok_or(Bad)?;
        let visible = match binding.member.visibility {
            0 => namespace(caller) == namespace(binding.declaring),
            1 | 4 => true, // public or protected, still require ancestry
            2 => caller == binding.declaring,
            _ => false,
        };
        if !visible
            || (!public && namespace(caller) != namespace(binding.qualifier))
            || (opcode != binding.read && opcode != binding.read + 7)
        {
            return Err(Error::Framework);
        }
        // A sibling with the same base cannot lend its qualifier. Helpers,
        // listeners and Application are absent from the verified chains.
        let mut owner = caller;
        for _ in 0..=MAX_BASES {
            if owner == binding.qualifier {
                return Ok(true);
            }
            owner = classes.get(owner).ok_or(Error::Framework)?.0;
        }
        Err(Error::Framework)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "Llib/Base;";
    const MIDDLE: &str = "Llib/Middle;";
    const CHILD: &str = "Lapp/Child;";
    const SIBLING: &str = "Lapp/Other;";

    fn catalog() -> Catalog<'static> {
        let field = |slot, kind, visibility| Member {
            slot,
            kind,
            visibility,
        };
        Catalog {
            classes: BTreeMap::from([
                (BASE, (ACTIVITY, true)),
                (MIDDLE, (BASE, true)),
                (CHILD, (MIDDLE, true)),
                (SIBLING, (MIDDLE, true)),
            ]),
            members: BTreeMap::from([
                ((BASE, "count", "I"), field(11, Field::Int, 4)),
                ((BASE, "ready", "Z"), field(12, Field::Int, 1)),
                ((BASE, "title", STRING), field(13, Field::String, 0)),
                ((BASE, "view", TEXT), field(14, Field::View, 4)),
                ((MIDDLE, "count", "I"), field(21, Field::Int, 2)),
            ]),
        }
    }

    #[test]
    fn exact_descriptor_and_nearest_declaration_win_even_if_private() {
        let catalog = catalog();
        for (name, ty) in [
            ("Count", "I"),
            ("count", "Z"),
            ("view", VIEW),
            ("title", CHAR_SEQUENCE),
        ] {
            assert!(catalog.lookup((CHILD, name, ty)).is_err());
        }
        let fields = Bindings(BTreeMap::from([
            (0, catalog.lookup((CHILD, "count", "I")).unwrap()),
            (1, catalog.lookup((BASE, "count", "I")).unwrap()),
            (2, catalog.lookup((MIDDLE, "count", "I")).unwrap()),
            (3, catalog.lookup((BASE, "title", STRING)).unwrap()),
        ]));
        assert_eq!(fields.slot(0, 8), 21);
        assert_eq!(fields.slot(1, 8), 11);
        let child = catalog.access(&fields, Some(CHILD));
        assert!(child.check(0, 0x52).is_err());
        assert_eq!(child.check(1, 0x59), Ok(true));
        assert!(child.check(2, 0x59).is_err());
        assert!(child.check(3, 0x54).is_err());
        let middle = catalog.access(&fields, Some(MIDDLE));
        assert_eq!(middle.check(2, 0x52), Ok(true));
        assert_eq!(middle.check(3, 0x5b), Ok(true));
        assert!(middle.check(0, 0x52).is_err());
    }

    #[test]
    fn inaccessible_qualifier_cannot_be_named_from_another_package() {
        let mut catalog = catalog();
        catalog.classes.insert(BASE, (ACTIVITY, false));
        let fields = Bindings(BTreeMap::from([
            (0, catalog.lookup((BASE, "ready", "Z")).unwrap()),
            (1, catalog.lookup((MIDDLE, "ready", "Z")).unwrap()),
        ]));
        let child = catalog.access(&fields, Some(CHILD));
        assert!(child.check(0, 0x55).is_err());
        assert_eq!(child.check(1, 0x5c), Ok(true));
        assert_eq!(
            catalog.access(&fields, Some(MIDDLE)).check(0, 0x55),
            Ok(true)
        );
    }

    #[test]
    fn inherited_access_requires_an_instance_in_the_named_chain_and_exact_opcodes() {
        let catalog = catalog();
        let fields = Bindings(BTreeMap::from([
            (0, catalog.lookup((CHILD, "view", TEXT)).unwrap()),
            (1, catalog.lookup((BASE, "view", TEXT)).unwrap()),
            (2, catalog.lookup((CHILD, "ready", "Z")).unwrap()),
            (3, catalog.lookup((BASE, "count", "I")).unwrap()),
        ]));
        for caller in [
            None,
            Some("Lapp/Child$Listener;"),
            Some("Llib/Helper;"),
            Some(APPLICATION),
        ] {
            let denied = catalog.access(&fields, caller);
            for (i, op) in [(0, 0x54), (1, 0x5b), (2, 0x55), (3, 0x59)] {
                assert!(denied.check(i, op).is_err());
            }
        }
        let sibling = catalog.access(&fields, Some(SIBLING));
        assert!(sibling.check(0, 0x54).is_err());
        assert_eq!(sibling.check(1, 0x54), Ok(true));
        let child = catalog.access(&fields, Some(CHILD));
        for (field, read) in [(0, 0x54), (1, 0x54), (2, 0x55), (3, 0x52)] {
            for opcode in 0x52..=0x63 {
                assert_eq!(
                    child.check(field, opcode) == Ok(true),
                    opcode == read || opcode == read + 7
                );
            }
        }
    }

    #[test]
    fn decoder_checks_local_ids_before_relocating_super_and_this_to_one_slot() {
        let catalog = catalog();
        let fields = Bindings(BTreeMap::from([
            (0, catalog.lookup((CHILD, "view", TEXT)).unwrap()),
            (1, catalog.lookup((BASE, "view", TEXT)).unwrap()),
        ]));
        let compile = |caller, store, target| {
            // iput-object v0, v1, this.view; iget-object v0, v1, super.view
            let words = [store, target, 0x1054, 1, 0x000e]
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            let (mut ops, _) = code::Compiler {
                owner: 0,
                listeners: &Default::default(),
                instances: &Default::default(),
                method: 0,
                client: None,
                client_init: None,
                launcher: 0,
                file_callback: false,
                screens: &Default::default(),
                application: None,
                methods: &[],
                field_owners: &[0, 1],
                inherited: Some(catalog.access(&fields, caller)),
                words: &words,
                registers: 2,
                outs: 0,
                types: &[CHILD, BASE],
                targets: &[],
                fields: &[Field::View, Field::View],
                strings: &[],
                returns: false,
                wide_return: false,
                widths: &[Widths::default()],
            }
            .compile(None)?;
            link::Bases {
                fields: 32,
                strings: 0,
                arrays: 0,
            }
            .relocate(&mut ops, &fields);
            Ok::<_, Error>(ops)
        };
        assert!(matches!(
            compile(Some(CHILD), 0x105b, 0).unwrap().as_slice(),
            [
                Op::Field {
                    field: 14,
                    store: true,
                    ..
                },
                Op::Field {
                    field: 14,
                    store: false,
                    ..
                },
                Op::Return(None)
            ]
        ));
        // Even an alias apparently owned by the current class must pass
        // the inherited access check. A global index is never a local one.
        assert!(compile(None, 0x105b, 0).is_err());
        assert!(compile(Some(SIBLING), 0x105b, 0).is_err());
        assert!(compile(Some(CHILD), 0x105b, 14).is_err());
        assert!(compile(Some(CHILD), 0x1059, 0).is_err());
        assert!(compile(Some(CHILD), 0x205b, 0).is_err());
    }
}
