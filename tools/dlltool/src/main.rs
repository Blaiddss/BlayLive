//! Substituto mínimo do `dlltool` do binutils: o Rust "gnu" traz um dlltool que
//! depende do assembler `as`, que não vem junto. Aqui geramos a import library direto.
use implib::{Flavor, ImportLibrary, MachineType};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let get = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .unwrap_or_else(|| panic!("falta {flag}"))
            .clone()
    };
    let (def, dll, out) = (get("-d"), get("-D"), get("-l"));
    let mut text = std::fs::read_to_string(def).expect("ler .def");
    if !text.contains("LIBRARY") {
        text = format!("LIBRARY \"{dll}\"\n{text}");
    }
    let lib = ImportLibrary::new(&text, MachineType::AMD64, Flavor::Gnu).expect("def inválido");
    let mut buf = std::io::Cursor::new(Vec::new());
    lib.write_to(&mut buf).expect("gerar .lib");
    let mut bytes = buf.into_inner();

    // A implib usa sempre os símbolos `_head_<dll>` e `<dll>_iname`. Várias crates
    // importam da mesma DLL, então eles colidem no link final e a tabela de imports
    // sai corrompida. Trocamos por um nome único, com o mesmo tamanho.
    let base = dll.replace('.', "_");
    let unique = unique_name(&format!("{out}|{dll}"), base.len());
    replace(&mut bytes, &format!("_head_{base}"), &format!("_head_{unique}"));
    replace(&mut bytes, &format!("{base}_iname"), &format!("{unique}_iname"));
    std::fs::write(out, bytes).expect("gravar .lib");
}

fn unique_name(seed: &str, len: usize) -> String {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut h: u64 = 0xcbf29ce484222325;
    for b in seed.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    (0..len)
        .map(|_| {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            CHARS[(h >> 32) as usize % CHARS.len()] as char
        })
        .collect()
}

fn replace(data: &mut [u8], from: &str, to: &str) {
    let (from, to) = (from.as_bytes(), to.as_bytes());
    assert_eq!(from.len(), to.len());
    let mut i = 0;
    while i + from.len() <= data.len() {
        if &data[i..i + from.len()] == from {
            data[i..i + from.len()].copy_from_slice(to);
            i += from.len();
        } else {
            i += 1;
        }
    }
}
