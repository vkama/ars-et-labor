//! Embute o ícone no executável. O GPUI usa o recurso 1 na janela e na barra de tarefas.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    embed_resource::compile("assets/icon.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
