//! Error type shared by the whole crate.

/// Everything that can go wrong while building, encoding, signing or
/// verifying Trust Graph data. There are no I/O errors: the core does no I/O.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A trust value was not a number, or was outside `-1..=1`.
    #[error("invalid trust value `{input}`: {reason}")]
    InvalidValue {
        /// The rejected input: its first 100 characters and `…` if it is
        /// longer, so a long input gives a short error (#475).
        input: String,
        /// Why it was rejected.
        reason: &'static str,
    },

    /// A Trust Atom field failed validation.
    #[error("invalid trust atom: {0}")]
    InvalidAtom(String),

    /// A content ID (`bafkrei…` or legacy `Qm…`) could not be decoded.
    #[error("invalid content ID: {0}")]
    InvalidId(String),

    /// A `did:key` (or multibase key) could not be decoded.
    #[error("invalid key: {0}")]
    InvalidKey(String),

    /// A credential is malformed (missing fields, wrong types, ...).
    #[error("invalid credential: {0}")]
    InvalidCredential(String),

    /// A DID, DID document or DID log is malformed or fails verification.
    #[error("invalid DID: {0}")]
    InvalidDid(String),

    /// A feed's index or atoms file is malformed.
    #[error("invalid feed: {0}")]
    InvalidFeed(String),

    /// A credential is well formed but its proof does not verify.
    #[error("verification failed: {0}")]
    Verification(String),

    /// No secure random source was available (`random` feature only).
    #[cfg(feature = "random")]
    #[error("random number generator failed: {0}")]
    Random(String),

    /// A reputon (RFC 7071) is malformed or can't be converted.
    #[error("invalid reputon: {0}")]
    InvalidReputon(String),

    /// An argument to an API call was out of range or malformed.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// An argument to an API call was larger than the API accepts (see
    /// [`crate::api::MAX_STRING_BYTES`] and [`crate::api::MAX_INPUT_LENGTH`]).
    #[error("input too large: {0}")]
    InputTooLarge(String),

    /// JSON (de)serialization failed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

impl Error {
    /// A stable code for the kind of error: the variant's name, e.g.
    /// `"InvalidAtom"` or `"Json"`. The JavaScript packages put it on the
    /// errors they throw as `code`, so callers can branch on the kind without
    /// matching messages. A code never changes once published; a new kind of
    /// error gets a new code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidValue { .. } => "InvalidValue",
            Self::InvalidAtom(_) => "InvalidAtom",
            Self::InvalidId(_) => "InvalidId",
            Self::InvalidKey(_) => "InvalidKey",
            Self::InvalidCredential(_) => "InvalidCredential",
            Self::InvalidDid(_) => "InvalidDid",
            Self::InvalidFeed(_) => "InvalidFeed",
            Self::Verification(_) => "Verification",
            #[cfg(feature = "random")]
            Self::Random(_) => "Random",
            Self::InvalidReputon(_) => "InvalidReputon",
            Self::InvalidInput(_) => "InvalidInput",
            Self::InputTooLarge(_) => "InputTooLarge",
            Self::Json(_) => "Json",
        }
    }
}

/// Shorthand for `Result<T, trustgraph_core::Error>`.
pub type Result<T, E = Error> = std::result::Result<T, E>;
