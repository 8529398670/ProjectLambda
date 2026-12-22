use std::collections::BTreeMap;

use anyhow::Result;
use jiff::Timestamp;

use super::Failure;
use crate::encryption::Uuid;
use crate::json::{Json, Object};

/// A kind of caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Someone who shows no key. Only `links.*` is for them.
    Anyone,
    /// The shell, with the sign-in cookie.
    Session,
    /// An app's page, with the key the shell added.
    Page,
    /// A running lambda, with its call key.
    Lambda,
}

/// Who a sign-in cookie belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SignedIn {
    pub session: Uuid,
    pub person: Uuid,
}

/// Who sent a request, once that is proven.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    /// They can be signed in all the same.
    Anyone(Option<SignedIn>),
    Session(SignedIn),
    Page,
    Lambda,
}

impl Caller {
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Self::Anyone(_) => Kind::Anyone,
            Self::Session(_) => Kind::Session,
            Self::Page => Kind::Page,
            Self::Lambda => Kind::Lambda,
        }
    }
}

/// Knows the keys and cookies the host has given out.
pub trait Callers: Send + Sync {
    /// Finds a page or lambda.
    ///
    /// # Errors
    ///
    /// `key_expired` for any key that is not good, whatever is wrong with it.
    fn by_key(&self, key: &str) -> Result<Caller, Failure>;

    /// Finds who is signed in with a cookie, if anyone is.
    ///
    /// # Errors
    ///
    /// Those of the disk.
    fn by_cookie(&self, cookie: &str) -> Result<Option<SignedIn>>;

    /// Whether the token belongs to the session.
    fn good_csrf(&self, signed_in: &SignedIn, token: &str) -> bool;

    /// Whether setup is finished.
    fn is_set_up(&self) -> bool;
}

/// One use of a verb.
#[derive(Debug)]
pub struct Call {
    pub request_id: Uuid,
    /// Saved with every change the call makes.
    pub action_id: Uuid,
    pub caller: Caller,
    /// The sign-in cookie as it was sent, or nothing.
    pub cookie: String,
    /// What the browser calls itself. It can be any text.
    pub browser: String,
    /// When whatever takes long has to stop.
    pub deadline: Option<Timestamp>,
    /// For the verb to fill in: the browser's new sign-in cookie, or an empty text
    /// to remove the one it has.
    pub set_cookie: Option<String>,
}

impl Call {
    /// Who is signed in.
    ///
    /// # Errors
    ///
    /// `not_signed_in` if nobody is.
    pub fn signed_in(&self) -> Result<SignedIn, Failure> {
        match self.caller {
            Caller::Session(signed_in) | Caller::Anyone(Some(signed_in)) => Ok(signed_in),
            _ => Err(Failure::not_signed_in()),
        }
    }
}

/// What a verb was sent. A key that the verb does not ask for is ignored, and a
/// null is the same as leaving the key out.
#[derive(Clone, Debug, Default)]
pub struct Input(pub(super) Object);

impl Input {
    /// Reads a text that has to be there.
    ///
    /// # Errors
    ///
    /// `bad_input` if it is not.
    pub fn text(&self, name: &str) -> Result<&str, Failure> {
        match self.0.get(name) {
            Some(Json::Text(text)) => Ok(text),
            None | Some(Json::Null) => {
                Err(Failure::bad_input(name, &format!("{name} is missing.")))
            }
            Some(_) => Err(Failure::bad_input(name, &format!("{name} must be a text."))),
        }
    }
}

/// What the registry knows about one verb.
#[derive(Clone, Copy, Debug)]
pub struct Verb {
    pub name: &'static str,
    /// Every kind of caller that may use it.
    pub callers: &'static [Kind],
    /// Whether it changes something. With a cookie, it then needs a CSRF token.
    pub changes: bool,
    /// Whether a session can use it while setup is not finished. What is for
    /// anyone always works.
    pub before_setup: bool,
}

impl Verb {
    #[must_use]
    pub fn is_for(&self, kind: Kind) -> bool {
        self.callers.contains(&kind)
    }
}

type Run = dyn Fn(&mut Call, &Input) -> Result<Json> + Send + Sync;

pub(super) struct Registered {
    pub verb: Verb,
    pub run: Box<Run>,
}

/// The sizes a caller has to keep to.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// In bytes.
    pub doc: u64,
    /// In bytes.
    pub call: u64,
    /// In changes.
    pub batch: u64,
}

/// Holds every verb. It is filled at the start and only read after.
#[derive(Default)]
pub struct Registry(BTreeMap<&'static str, Registered>);

impl Registry {
    /// Adds a verb. An error of `run` that is not a `Failure` reaches the log only,
    /// and the caller gets `host_failed`.
    ///
    /// # Panics
    ///
    /// If its name is not good or is taken, so that the host does not start with a
    /// mistake in it.
    pub fn add(
        &mut self,
        verb: Verb,
        run: impl Fn(&mut Call, &Input) -> Result<Json> + Send + Sync + 'static,
    ) {
        assert!(is_verb_name(verb.name) && !verb.callers.is_empty(), "{} is wrong", verb.name);
        let old = self.0.insert(verb.name, Registered { verb, run: Box::new(run) });
        assert!(old.is_none(), "{} is there twice", verb.name);
    }

    /// Adds `host.describe`, which tells a caller what this host can do for it. It
    /// has to be the last one, because it lists the others.
    pub fn add_describe(&mut self, limits: Limits) {
        const CALLERS: &[Kind] = &[Kind::Page, Kind::Lambda];
        let name = "host.describe";
        let mut verbs: Vec<Verb> = self.0.values().map(|registered| registered.verb).collect();
        let verb = Verb { name, callers: CALLERS, changes: false, before_setup: false };
        verbs.push(verb);
        verbs.sort_by_key(|verb| verb.name);
        self.add(verb, move |call, _| {
            let kind = call.caller.kind();
            let names = verbs.iter().filter(|verb| verb.is_for(kind)).map(|verb| verb.name);
            Ok(Json::object([
                ("verbs", names.collect::<Vec<_>>().into()),
                (
                    "limits",
                    Json::object([
                        ("doc", limits.doc.into()),
                        ("call", limits.call.into()),
                        ("batch", limits.batch.into()),
                    ]),
                ),
                ("features", Json::List(Vec::new())),
            ]))
        });
    }

    pub(super) fn find(&self, name: &str) -> Option<&Registered> {
        self.0.get(name)
    }
}

/// Whether it is written as `group.name`, in lowercase and with `_` between words.
pub(super) fn is_verb_name(name: &str) -> bool {
    let word = |word: &str| {
        word.starts_with(|letter: char| letter.is_ascii_lowercase())
            && word.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'_'))
    };
    name.split_once('.').is_some_and(|(group, name)| word(group) && word(name))
}
