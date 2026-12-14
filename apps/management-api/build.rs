fn main() {
    // Re-expand sqlx::migrate! when a migration is added on stable Rust.
    println!("cargo:rerun-if-changed=../../database/migrations");
}
