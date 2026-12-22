use serde_json::Value;

pub const CANNOT_KEEP: &str = "Windows could not protect the sign-in on this PC, so Notes did not keep it.";
const SERVICE: &str = "Notes";
const ACCOUNT: &str = "github-sign-in";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignIn {
    pub token: String,
    pub login: String,
}

pub trait TokenStore: Send + Sync {
    fn can_keep(&self) -> bool;
    fn read(&self) -> Option<SignIn>;
    fn write(&self, sign_in: &SignIn) -> Result<(), String>;
    fn clear(&self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    NoStore,
    Failed(String),
}

pub trait Secrets: Send + Sync {
    fn available(&self) -> bool;
    fn get(&self) -> Option<String>;
    fn set(&self, text: &str) -> Result<(), SecretError>;
    fn delete(&self);
}

pub fn sign_in_from_text(text: &str) -> Option<SignIn> {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(text) else { return None };
    let token = map.get("token").and_then(Value::as_str).filter(|t| !t.is_empty())?;
    let login = map.get("login").and_then(Value::as_str)?;
    Some(SignIn { token: token.to_owned(), login: login.to_owned() })
}

pub fn sign_in_text(sign_in: &SignIn) -> String {
    serde_json::json!({ "token": sign_in.token, "login": sign_in.login }).to_string()
}

pub struct KeptToken<S: Secrets> {
    secrets: S,
}

impl<S: Secrets> KeptToken<S> {
    pub fn new(secrets: S) -> Self {
        Self { secrets }
    }
}

impl<S: Secrets> TokenStore for KeptToken<S> {
    fn can_keep(&self) -> bool {
        self.secrets.available()
    }

    fn read(&self) -> Option<SignIn> {
        sign_in_from_text(&self.secrets.get()?)
    }

    fn write(&self, sign_in: &SignIn) -> Result<(), String> {
        if !self.can_keep() {
            return Err(CANNOT_KEEP.to_owned());
        }
        match self.secrets.set(&sign_in_text(sign_in)) {
            Ok(()) => Ok(()),
            Err(SecretError::NoStore) => Err(CANNOT_KEEP.to_owned()),
            Err(SecretError::Failed(e)) => Err(format!("Notes could not save the sign-in: {e}")),
        }
    }

    fn clear(&self) {
        self.secrets.delete();
    }
}

pub struct SystemSecrets {
    service: String,
    account: String,
}

impl Default for SystemSecrets {
    fn default() -> Self {
        Self { service: SERVICE.to_owned(), account: ACCOUNT.to_owned() }
    }
}

impl SystemSecrets {
    fn entry(&self) -> Option<keyring::Entry> {
        keyring::Entry::new(&self.service, &self.account).ok()
    }
}

impl Secrets for SystemSecrets {
    fn available(&self) -> bool {
        keyring::Entry::store_status().is_ok()
    }

    fn get(&self) -> Option<String> {
        self.entry()?.get_password().ok()
    }

    fn set(&self, text: &str) -> Result<(), SecretError> {
        let entry = self.entry().ok_or(SecretError::NoStore)?;
        entry.set_password(text).map_err(|e| match e {
            keyring::Error::NoStorageAccess(_) | keyring::Error::NoDefaultStore => SecretError::NoStore,
            other => SecretError::Failed(other.to_string()),
        })
    }

    fn delete(&self) {
        if let Some(entry) = self.entry() {
            let _ = entry.delete_credential();
        }
    }
}

pub fn system_token_store() -> KeptToken<SystemSecrets> {
    KeptToken::new(SystemSecrets::default())
}
