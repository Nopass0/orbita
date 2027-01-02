//! Check putVal as one complete body, including the two synchronized
//! regions with their common release handler. Execution may enter this
//! method only on the same receiver and key as the preceding miss.
use super::*;

pub(super) fn link(
    s: &mut Symbols<'_, '_>,
    class: &DexClass,
    get: &Lookup,
    n: &Types,
    fields: [u16; 4],
) -> Result<(Body, u16)> {
    let m = method(class, "putVal", PUT, 0x10)?;
    let mut c = guarded(s, class, m, (16, 4, 5, 173), &[(62, 138), (157, 158)], 156)?;
    let mut f = Control::default();
    let owner = &class.descriptor;
    f.branch(&mut c, 0x0d38, 165)?;
    f.branch(&mut c, 0x0e38, 165)?;
    same(c.invoke(0x6e, &[13], OBJECT, "hashCode", "()I")?, get.hash)?;
    c.fixed(0x000a, Op::Result(0))?;
    same(c.invoke(0x71, &[0], owner, "spread", "(I)I")?, get.spread)?;
    c.fixed(0x000a, Op::Result(0))?;
    c.fixed(0x0112, Op::Const(1, 0))?;
    field(&mut c, 0x54, 2, 12, get.table)?;
    f.mark(&c, 15)?;
    f.branch(&mut c, 0x0238, 159)?;
    c.fixed(0x2321, Op::ArrayLength(3, 2))?;
    c.fixed(0x3401, Op::Move(4, 3))?;
    f.branch(&mut c, 0x0339, 23)?;
    f.jump(&mut c, 159, true)?;
    f.mark(&c, 23)?;
    literal(&mut c, 0, 3, 4, -1)?;
    c.fixed(
        0x03b5,
        Op::Math {
            operation: 5,
            dst: 3,
            left: 3,
            right: 0,
        },
    )?;
    c.fixed(0x3501, Op::Move(5, 3))?;
    let read = alloc::format!("({}I){}", n.array, n.node);
    let read_id = c.invoke(0x71, &[2, 3], owner, "tabAt", &read)?;
    c.fixed(0x030c, Op::Result(3))?;
    c.fixed(0x3607, Op::Move(6, 3))?;
    c.fixed(0x0712, Op::Const(7, 0))?;
    f.branch(&mut c, 0x0339, 48)?;
    if c.allocate(3, &n.node)? != get.node {
        return Err(Bad);
    }
    let constructor = alloc::format!("(I{OBJECT}{OBJECT}{})V", n.node);
    let init = c.invoke(0x70, &[3, 0, 13, 14, 7], &n.node, "<init>", &constructor)?;
    let cas = alloc::format!("({}I{}{})Z", n.array, n.node, n.node);
    c.invoke(0x71, &[2, 5, 7, 3], owner, "casTabAt", &cas)?;
    c.fixed(0x030a, Op::Result(3))?;
    f.branch(&mut c, 0x0338, 163)?;
    f.jump(&mut c, 150, true)?;
    f.mark(&c, 48)?;
    let [hash, key, value, next] = fields;
    field(&mut c, 0x52, 3, 6, hash)?;
    c.fixed(0x3801, Op::Move(8, 3))?;
    c.fixed(0xf912, Op::Const(9, -1))?;
    f.branch(&mut c, 0x9333, 60)?;
    let transfer = alloc::format!("({}{}){}", n.array, n.node, n.array);
    let helper = c.invoke(0x6e, &[12, 2, 6], owner, "helpTransfer", &transfer)?;
    same(
        helper,
        usize::from(method(class, "helpTransfer", &transfer, 0x10)?.id),
    )?;
    c.fixed(0x020c, Op::Result(2))?;
    f.jump(&mut c, 163, true)?;
    f.mark(&c, 60)?;
    c.fixed(0x0312, Op::Const(3, 0))?;
    c.fixed(
        0x061d,
        Op::Monitor {
            enter: true,
            register: 6,
        },
    )?;
    same(c.invoke(0x71, &[2, 5], owner, "tabAt", &read)?, read_id)?;
    c.fixed(0x090c, Op::Result(9))?;
    f.branch(&mut c, 0x6933, 137)?;
    f.branch(&mut c, 0x083a, 115)?;
    c.fixed(0x1112, Op::Const(1, 1))?;
    c.fixed(0x6907, Op::Move(9, 6))?;
    f.mark(&c, 72)?;
    field(&mut c, 0x52, 10, 9, hash)?;
    f.branch(&mut c, 0x0a33, 97)?;
    field(&mut c, 0x54, 10, 9, key)?;
    c.fixed(0xab07, Op::Move(11, 10))?;
    f.branch(&mut c, 0xda32, 89)?;
    f.branch(&mut c, 0x0b38, 97)?;
    same(
        c.invoke(0x6e, &[13, 11], OBJECT, "equals", "(Ljava/lang/Object;)Z")?,
        get.equals,
    )?;
    c.fixed(0x0a0a, Op::Result(10))?;
    f.branch(&mut c, 0x0a38, 97)?;
    f.mark(&c, 89)?;
    field(&mut c, 0x54, 10, 9, value)?;
    c.fixed(0xa307, Op::Move(3, 10))?;
    f.branch(&mut c, 0x0f39, 111)?;
    field(&mut c, 0x5b, 14, 9, value)?;
    f.jump(&mut c, 111, false)?;
    f.mark(&c, 97)?;
    c.fixed(0x9a07, Op::Move(10, 9))?;
    field(&mut c, 0x54, 11, 9, next)?;
    c.fixed(0xb907, Op::Move(9, 11))?;
    f.branch(&mut c, 0x0b39, 112)?;
    if c.allocate(11, &n.node)? != get.node {
        return Err(Bad);
    }
    same(
        c.invoke(0x70, &[11, 0, 13, 14, 7], &n.node, "<init>", &constructor)?,
        init,
    )?;
    field(&mut c, 0x5b, 11, 10, next)?;
    c.fixed(0, Op::Nop)?;
    f.mark(&c, 111)?;
    f.jump(&mut c, 137, false)?;
    f.mark(&c, 112)?;
    literal(&mut c, 0, 1, 1, 1)?;
    f.jump(&mut c, 72, false)?;
    f.mark(&c, 115)?;
    c.require(0x6920)?;
    let tree = c.word()?;
    let (_, tree_class) = lookup(c.symbols, class.file, tree)?;
    if tree_class.descriptor != n.tree || tree_class.parent.as_deref() != Some(n.node.as_str()) {
        return Err(Bad);
    }
    c.emit(Op::Startup(StartupOp::Implements {
        dst: 9,
        object: 6,
        interface: tree,
    }));
    f.branch(&mut c, 0x0938, 137)?;
    c.fixed(0x2112, Op::Const(1, 2))?;
    c.fixed(0x6907, Op::Move(9, 6))?;
    if c.cast(9, &n.tree)? != tree {
        return Err(Bad);
    }
    let put_tree = alloc::format!("(I{OBJECT}{OBJECT}){}", n.tree_node);
    let id = c.invoke(0x6e, &[9, 0, 13, 14], &n.tree, "putTreeVal", &put_tree)?;
    same(
        id,
        usize::from(method(&tree_class, "putTreeVal", &put_tree, 0x10)?.id),
    )?;
    c.fixed(0x090c, Op::Result(9))?;
    c.fixed(0x9a07, Op::Move(10, 9))?;
    f.branch(&mut c, 0x0938, 137)?;
    field(&mut c, 0x54, 9, 10, value)?;
    c.fixed(0x9307, Op::Move(3, 9))?;
    f.branch(&mut c, 0x0f39, 137)?;
    field(&mut c, 0x5b, 14, 10, value)?;
    f.mark(&c, 137)?;
    c.fixed(
        0x061e,
        Op::Monitor {
            enter: false,
            register: 6,
        },
    )?;
    f.branch(&mut c, 0x0138, 163)?;
    c.fixed(0x0913, Op::Const(9, 8))?;
    c.require(8)?;
    f.branch(&mut c, 0x9134, 147)?;
    let treeify = alloc::format!("({}I)V", n.array);
    let id = c.invoke(0x70, &[12, 2, 5], owner, "treeifyBin", &treeify)?;
    same(
        id,
        usize::from(method(class, "treeifyBin", &treeify, 0x12)?.id),
    )?;
    f.mark(&c, 147)?;
    f.branch(&mut c, 0x0338, 150)?;
    c.fixed(0x0311, Op::Return(Some(3)))?;
    f.mark(&c, 150)?;
    long(&mut c, 0x0216, Long::Const(2, 1))?;
    c.require(1)?;
    c.invoke(0x70, &[12, 2, 3, 1], owner, "addCount", "(JI)V")?;
    c.fixed(0x0711, Op::Return(Some(7)))?;
    let handler = c.ops.len();
    c.fixed(0x070d, Op::Startup(StartupOp::Catch(7)))?;
    c.fixed(
        0x061e,
        Op::Monitor {
            enter: false,
            register: 6,
        },
    )?;
    c.fixed(0x0727, Op::Startup(StartupOp::Throw(7, 158)))?;
    f.mark(&c, 159)?;
    c.invoke(
        0x70,
        &[12],
        owner,
        "initTable",
        &alloc::format!("(){}", n.array),
    )?;
    c.fixed(0x020c, Op::Result(2))?;
    f.mark(&c, 163)?;
    f.jump(&mut c, 15, true)?;
    f.mark(&c, 165)?;
    c.allocate(0, NULL)?;
    c.invoke(0x70, &[0], NULL, "<init>", "()V")?;
    f.jump(&mut c, 172, false)?;
    f.mark(&c, 171)?;
    c.fixed(0x0027, Op::Startup(StartupOp::Throw(0, 171)))?;
    f.mark(&c, 172)?;
    f.jump(&mut c, 171, false)?;
    f.resolve(&mut c)?;
    let mut result = c.finish(m)?;
    result.handler = Some(handler);
    Ok((result, tree))
}
