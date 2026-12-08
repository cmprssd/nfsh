use frostbite::{
    dxbc,
    ebx::name_hash,
    shaderdb::{self, ShaderDb},
    store::Store,
};
use std::collections::BTreeSet;
const N: &[&str] = &[
    "add",
    "and",
    "break",
    "breakc",
    "call",
    "callc",
    "case",
    "continue",
    "continuec",
    "cut",
    "default",
    "deriv_rtx",
    "deriv_rty",
    "discard",
    "div",
    "dp2",
    "dp3",
    "dp4",
    "else",
    "emit",
    "emitthencut",
    "endif",
    "endloop",
    "endswitch",
    "eq",
    "exp",
    "frc",
    "ftoi",
    "ftou",
    "ge",
    "iadd",
    "if",
    "ieq",
    "ige",
    "ilt",
    "imad",
    "imax",
    "imin",
    "imul",
    "ine",
    "ineg",
    "ishl",
    "ishr",
    "itof",
    "label",
    "ld",
    "ld_ms",
    "log",
    "loop",
    "lt",
    "mad",
    "min",
    "max",
    "customdata",
    "mov",
    "movc",
    "mul",
    "ne",
    "nop",
    "not",
    "or",
    "resinfo",
    "ret",
    "retc",
    "round_ne",
    "round_ni",
    "round_pi",
    "round_z",
    "rsq",
    "sample",
    "sample_c",
    "sample_c_lz",
    "sample_l",
    "sample_d",
    "sample_b",
    "sqrt",
    "switch",
    "sincos",
    "udiv",
    "ult",
    "uge",
    "umul",
    "umad",
    "umax",
    "umin",
    "ushr",
    "utof",
    "xor",
];
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let store = Store::open(std::path::Path::new(&a[1])).unwrap();
    let db = ShaderDb::read_vehicles(&store).unwrap();
    let h = name_hash(&a[2].to_lowercase());
    let mut seen = BTreeSet::new();
    let mut entries = store.entries().unwrap();
    let want: Option<u32> = a.get(3).map(|s| s.parse().unwrap());
    for p in db.permutations_of(h) {
        if !seen.insert((p.program, p.block)) {
            continue;
        }
        let Some(asset) = store.res(&shaderdb::program_name(&db.programs[p.program as usize]))
        else {
            continue;
        };
        let code = dxbc::parse(&entries.read(asset.location).unwrap()).unwrap();
        println!(
            "program {} block {} len {} outputs {:?} textures {} consts {}",
            p.program,
            p.block,
            code.len(),
            dxbc::outputs(&code),
            db.blocks[p.block as usize].len(),
            db.constants[p.block as usize].len()
        );
        if want != Some(p.program) {
            continue;
        }
        let wanted: BTreeSet<u32> = db.blocks[p.block as usize]
            .iter()
            .map(|b| b.texture)
            .collect();
        let names = shaderdb::texture_names(&store, &wanted);
        for b in &db.blocks[p.block as usize] {
            println!(
                "  t{} {}",
                b.slot,
                names
                    .get(&b.texture)
                    .cloned()
                    .unwrap_or(format!("{:08x}", b.texture))
            );
        }
        for c in &db.constants[p.block as usize] {
            println!("  cb1[{}] {} {:?}", c.register, c.name, c.default);
        }
        for (i, ins) in code.iter().enumerate() {
            let ops: Vec<String> = ins
                .operands
                .iter()
                .map(|o| {
                    let s: String = o
                        .components
                        .iter()
                        .map(|&c| b"xyzw"[c as usize] as char)
                        .collect();
                    let neg = if o.negated { "-" } else { "" };
                    match o.kind {
                        dxbc::Kind::Temp => format!("{neg}r{}.{}", o.register, s),
                        dxbc::Kind::Input => format!("{neg}v{}.{}", o.register, s),
                        dxbc::Kind::Output => format!("o{}.{}", o.register, &s[..o.written.max(1)]),
                        dxbc::Kind::Texture => format!("t{}.{}", o.register, s),
                        dxbc::Kind::Constant { buffer } => {
                            format!("{neg}cb{buffer}[{}].{}", o.register, s)
                        }
                        dxbc::Kind::Literal(v) => {
                            format!("{neg}l({},{},{},{})", v[0], v[1], v[2], v[3])
                        }
                        dxbc::Kind::Other => format!("?{}", o.register),
                    }
                })
                .collect();
            println!(
                "{i:4} {} {}",
                N.get(ins.opcode as usize).copied().unwrap_or("op?"),
                ops.join(", ")
            );
        }
    }
}
