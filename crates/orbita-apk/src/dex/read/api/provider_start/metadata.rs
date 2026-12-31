//! A PackageManager lookup can supply a real XML parser only after the
//! signed helper has selected the metadata branch and the exact key.
use super::*;

const BUNDLE: &str = "Landroid/os/Bundle;";
const ARGUMENT: &str = "Ljava/lang/IllegalArgumentException;";
const BUILDER: &str = "Ljava/lang/StringBuilder;";

pub(crate) struct XmlCall {
    pub field: u16,
    pub key: u16,
    pub load: u16,
    pub next: u16,
}

impl Cursor<'_> {
    pub(super) fn allocate(&mut self, symbols: &mut Symbols<'_, '_>, owner: &str) -> Result<u8> {
        let dst = self.local(0x22)?;
        let kind = self.next()?;
        if symbols.ty(kind as usize)? != owner {
            return Err(Bad);
        }
        self.ops
            .push(Op::Startup(StartupOp::Allocate { dst, kind }));
        Ok(dst)
    }

    fn argument(&mut self, symbols: &mut Symbols<'_, '_>, exception: u8, text: u8) -> Result<u16> {
        if text == exception {
            return Err(Bad);
        }
        let init = self.invoke(0x70, &[exception, text])?;
        import(symbols, init, ARGUMENT, "<init>", "(Ljava/lang/String;)V")?;
        self.throw(exception)?;
        Ok(init)
    }
}

impl Parser {
    pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn xml_admitted(
        &self,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> bool {
        [BUNDLE, ARGUMENT, BUILDER]
            .into_iter()
            .all(|name| lookup(name).is_none())
    }

    pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn link_xml(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        scope: &mut Scope,
        class: &DexClass,
        parser: &Method,
    ) -> Result<Method> {
        let method = class.method(&self.metadata_name, META_PROTO).ok_or(Bad)?;
        if method.id != self.metadata {
            return Err(Bad);
        }
        let mut c = Cursor::straight(symbols.d, class, method, 4, 3, 128)?;
        let context = c.this;
        let owner = context + 1;
        let info = context + 2;
        let resource = context + 3;
        let absent = c.branch(0x38, info)?;
        let (bundle, field) = c.member(0x54, info)?;
        let d = symbols.d;
        let row = Table::read(d, 80, 8)?.at(field as usize)?;
        if symbols.ty(d.u16(row)?)? != INFO
            || symbols.ty(d.u16(row + 2)?)? != BUNDLE
            || symbols.symbol(d.word(row + 4)?)? != "metaData"
        {
            return Err(Bad);
        }
        let (label, key) = c.string(symbols, scope)?;
        if bundle == label || scope.strings[key as usize].1 != crate::providers::FILE_PATHS {
            return Err(Bad);
        }
        let declared = c.branch(0x39, bundle)?;
        let empty = c.branch(0x38, resource)?;
        let fresh = c.allocate(symbols, BUNDLE)?;
        let literal = c.take(0x12)?;
        let count = literal & 15;
        if fresh == label
            || literal >> 4 != 1
            || count >= context
            || [fresh, label].contains(&count)
        {
            return Err(Bad);
        }
        c.ops.push(Op::Const(count, 1));
        let init = c.invoke(0x70, &[fresh, count])?;
        import(symbols, init, BUNDLE, "<init>", "(I)V")?;
        if c.take(0x5b)? != fresh | (info << 4) || c.next()? != field {
            return Err(Bad);
        }
        c.ops.push(Op::ProviderField {
            register: fresh,
            field,
            store: true,
        });
        let (set, id) = c.member(0x54, info)?;
        if set == label || id != field {
            return Err(Bad);
        }
        let put = c.invoke(0x6e, &[set, label, resource])?;
        import(symbols, put, BUNDLE, "putInt", "(Ljava/lang/String;I)V")?;
        c.target(declared)?;
        c.target(empty)?;
        if c.next()? != 0 {
            return Err(Bad);
        }
        c.ops.push(Op::Nop);
        if c.invoke(0x6e, &[context])? != self.manager {
            return Err(Bad);
        }
        let pm = c.result()?;
        if pm == label {
            return Err(Bad);
        }
        let load = c.invoke(0x6e, &[info, pm, label])?;
        import(
            symbols,
            load,
            INFO,
            "loadXmlMetaData",
            "(Landroid/content/pm/PackageManager;Ljava/lang/String;)Landroid/content/res/XmlResourceParser;",
        )?;
        let xml = c.result()?;
        let missing = c.branch(0x38, xml)?;
        if c.take(0x11)? != xml {
            return Err(Bad);
        }
        c.ops.push(Op::Return(Some(xml)));

        c.target(missing)?;
        let exception = c.allocate(symbols, ARGUMENT)?;
        let (text, _) = c.string(symbols, scope)?;
        let ctor = c.argument(symbols, exception, text)?;
        c.target(absent)?;
        let exception = c.allocate(symbols, ARGUMENT)?;
        let builder = c.allocate(symbols, BUILDER)?;
        if exception == builder {
            return Err(Bad);
        }
        let start = c.invoke(0x70, &[builder])?;
        import(symbols, start, BUILDER, "<init>", "()V")?;
        let (prefix, _) = c.string(symbols, scope)?;
        if [builder, exception].contains(&prefix) {
            return Err(Bad);
        }
        let append = c.invoke(0x6e, &[builder, prefix])?;
        import(
            symbols,
            append,
            BUILDER,
            "append",
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        )?;
        if c.invoke(0x6e, &[builder, owner])? != append {
            return Err(Bad);
        }
        let to_string = c.invoke(0x6e, &[builder])?;
        import(
            symbols,
            to_string,
            BUILDER,
            "toString",
            "()Ljava/lang/String;",
        )?;
        let message = c.result()?;
        if c.argument(symbols, exception, message)? != ctor {
            return Err(Bad);
        }

        let at=parser.ops.iter().position(|op|matches!(op, Op::Invoke{target:Call::Local(id),..} if *id==usize::from(self.metadata))).ok_or(Bad)?;
        let [
            Op::Result(dst),
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            },
            Op::Result(_),
        ] = parser.ops.get(at + 1..at + 4).ok_or(Bad)?
        else {
            return Err(Bad);
        };
        let next = u16::try_from(*id).map_err(|_| Bad)?;
        if *dst != args[0] {
            return Err(Bad);
        }
        import(symbols, next, XML_PARSER, "next", "()I")?;
        let method = c.finish(4)?;
        self.xml = Some(XmlCall {
            field,
            key,
            load,
            next,
        });
        Ok(method)
    }
}
