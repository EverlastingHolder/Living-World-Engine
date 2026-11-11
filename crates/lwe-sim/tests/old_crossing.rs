use lwe_sim::fixture::{Fixture, load_old_crossing_v0};

pub fn fixture() -> Fixture {
    load_old_crossing_v0().expect("reference fixture is valid")
}
