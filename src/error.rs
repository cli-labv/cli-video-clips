use std::fmt::{Display, Formatter};

#[derive(Debug)]
pub enum AppError {
    Usage(String),
    MissingTools(Vec<String>),
    Cancelled,
    Failure(anyhow::Error),
}

impl Display for AppError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usage(message) => write!(formatter, "{message}"),
            Self::MissingTools(tools) => write!(
                formatter,
                "faltan o no funcionan los binarios: {}",
                tools.join(", ")
            ),
            Self::Cancelled => write!(formatter, "operación cancelada"),
            Self::Failure(error) => write!(formatter, "{error:#}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<anyhow::Error> for AppError {
    fn from(error: anyhow::Error) -> Self {
        Self::Failure(error)
    }
}

pub type AppResult<T> = Result<T, AppError>;
