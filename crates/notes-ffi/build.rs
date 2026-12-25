//! Build script for `notes-ffi`: generates the UniFFI scaffolding from the
//! UDL interface.

fn main() {
    uniffi::generate_scaffolding("src/notes_ffi.udl").expect("UDL scaffolding");
}
