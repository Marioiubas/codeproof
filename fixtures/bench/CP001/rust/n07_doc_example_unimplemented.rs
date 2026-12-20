/// A unit of work run by the scheduler.
///
/// Implementors only need `run`; the rest have defaults:
///
/// ```ignore
/// struct Nightly;
/// impl Job for Nightly {
///     fn run(&mut self) -> Result<(), JobError> { unimplemented!() }
/// }
/// ```
pub trait Job {
    fn run(&mut self) -> Result<(), JobError>;

    fn name(&self) -> &str {
        std::any::type_name::<Self>()
    }
}

#[derive(Debug)]
pub struct JobError(pub String);
