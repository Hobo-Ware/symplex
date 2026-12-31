use crate::app::Shared;
use crate::http::{Fail, Req};
use crate::model::*;

pub fn contents(_app: &Shared, _req: &Req, _id: Id) -> Result<Vec<Id>, Fail> {
    Err(Fail::MISSING)
}
