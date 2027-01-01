//! One composition, multiple sources. No window or platform handles.
mod context;
mod dictionary;
mod search;
mod spelling;
pub use dictionary::{Dictionary, Verified};
pub use search::{Candidate, Decoder, Frequency, Length, Lexeme, Scorer};
pub use spelling::{Parser, Phonetic, Token};
mod composition;
pub use composition::{Action, Composition, Frame, Selection};
use inkflow_project_data::pack;
pub mod config;
pub mod routing;
pub mod session;
pub mod module;
pub use inkflow_lexicon as index;

pub mod resources;
