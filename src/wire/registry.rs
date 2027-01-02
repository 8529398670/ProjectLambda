use std::collections::{ BTreeMap , BTreeSet };
use std::sync::{ Arc , Mutex , PoisonError };
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;

use super::request::take_action;
use super::{ Beside , Came , Cookie , Failure , Site };
use crate::actions::{ About , TAKEN_BACK };
use crate::always::Running;
use crate::api_keys::Opener;
use crate::encryption::{ SignPublicKey , Uuid };
use crate::jobs::InJob;
use crate::json::{ Json , Object };
use crate::keys::Ending;
use crate::lambdas::{ Keyed , Outside };
use crate::links::Visit;
use crate::pieces::Trial;
use crate::retries::Retry;
use crate::room::Asker;
use crate::room::{ Held , Part , Seat , Share };
use crate::sandboxes::Step;
use crate::schedules::Alone;

/// A kind of caller.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Kind {
	/// Someone who shows no key. Only signing in is for them.
	Anyone ,
	/// The shell, with the sign-in cookie.
	Session ,
	/// An app's page, with the key the shell added.
	Page ,
	/// A running lambda, with its call key.
	Lambda ,
	/// An app's page that somebody opened with a link and no account. Few verbs are for it.
	Visitor ,
	/// A script or an app elsewhere, with an API key. [`FOR_KEYS`] has its verbs.
	Key ,
}

/// Who a sign-in cookie belongs to.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct SignedIn {
	pub session: Uuid ,
	pub person: Uuid ,
}

/// What a key may do with the docs of a collection.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord ) ]
pub enum Access {
	/// Only making new docs, and finding out nothing about those that are there.
	Add ,
	/// Adding is no part of it.
	Read ,
	/// Reading too.
	Write ,
}

/// What a page key or a call key reaches. It is fixed when the key is made.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Reach {
	pub instance: Uuid ,
	/// The account it acts for.
	pub account: Uuid ,
	/// The app that all of it began in.
	pub app: Uuid ,
	/// By the name of the collection.
	pub collections: BTreeMap<String , Access> ,
	/// The full names of the lambdas it can call.
	pub lambdas: BTreeSet<String> ,
	/// The page or lambda itself, and its full name.
	pub piece: Uuid ,
	pub name: String ,
	/// The repo that it is in, for the short names of lambdas.
	pub repo: String ,
	/// The versions that are checked right now, if this is a part of such a check.
	pub trial: Option<Arc<Trial>> ,
	/// The names of the secrets that a lambda lists.
	pub secrets: BTreeSet<String> ,
	/// The outside services that it lists, each with what it has to be allowed there. Those with a
	/// key have nothing.
	pub accounts: BTreeMap<String , Option<BTreeSet<String>>> ,
	/// The call that a lambda has this for.
	pub run: Option<Run> ,
	/// Whether anything of it can come from end-to-end docs. Then nothing of it is kept.
	pub is_keyed: bool ,
	/// The end-to-end docs that a lambda can open.
	pub keyed: Option<Arc<Keyed>> ,
	/// Ends with the call of a lambda, and with the session of a page.
	pub ending: Ending ,
	/// The link that it came through, if there is no account. The link counts as one then.
	pub visit: Option<Arc<Visit>> ,
	/// The API key that all of it began with.
	pub key: Option<Uuid> ,
	/// What runs it with nobody there, and it all counts as begun with the ID of that.
	pub alone: Option<Alone> ,
	/// Whether its lambdas reach no more than it does itself, whatever they list.
	pub is_tight: bool ,
	/// What opens end-to-end docs, as long as a request with an API key runs. The lambda that it
	/// calls can only add docs with it, and passes it on to no other.
	pub opener: Option<Arc<Opener>> ,
	/// For a lambda that reaches every site: the only thing it can do here is bring files.
	pub fetcher: Option<Arc<Fetcher>> ,
}

/// What a lambda has that reaches every site.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Fetcher {
	pub into: Option<Into> ,
}

/// The one doc that such a lambda can add files to. It learns nothing about it.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Into {
	/// The UUIDs of the collection and the doc.
	pub doc: ( Uuid , Uuid ) ,
	/// What reaches it, for the host.
	pub reach: Reach ,
}

/// A running call of a lambda. What the lambda asks for belongs to the same action.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Run {
	/// Of the first call in the chain.
	pub request_id: Uuid ,
	pub action_id: Uuid ,
	/// What its changes are a part of.
	pub about: About ,
	/// When it is over at the latest.
	pub ends: Timestamp ,
	pub step: Arc<Step> ,
	/// The page that all of it began with.
	pub page: Uuid ,
	/// The job that it is a part of, if there is one.
	pub job: Option<InJob> ,
	/// Whether it did something that the host cannot take back.
	pub outside: Outside ,
	/// The always-on lambda that this is, if it is one.
	pub always: Option<Arc<Running>> ,
}

impl Reach {
	/// Whether it is that of a lambda that runs for a job.
	#[ must_use ]
	pub fn is_in_job( &self ) -> bool {
		self.run.as_ref().is_some_and( |run| run.job.is_some() )
	}

	/// The same for the next request of an always-on lambda. For any other there is nothing.
	pub( crate ) fn anew( &self ) -> Option<Self> {
		let run = self.run.as_ref().filter( |run| run.always.is_some() )?;
		let run = Run {
			action_id: Uuid::random() ,
			outside: Outside::default() ,
			step: Arc::new( run.step.anew() ) ,
			..run.clone()
		};
		Some( Self { run: Some( run ) , ..self.clone() } )
	}

	/// Notes that a lambda changed something which only lambdas write. An undo of docs does not reach
	/// that, so it is for the lambda that takes its calls back.
	pub( crate ) fn note_written( &self ) {
		// The one that takes something back is not taken back itself. A check does nothing real.
		if let Some( run ) = self.run.as_ref().filter( |run| run.about.undoes.is_none() )
			&& self.trial.is_none()
		{
			run.outside.mark_written();
		}
	}

	/// Whether it reaches what is in a collection. Who can only add there does not.
	#[ must_use ]
	pub fn reads( &self , collection: &str ) -> bool {
		self.collections.get( collection ).is_some_and( |access| *access >= Access::Read )
	}

	/// Who takes turns with others: the account, whatever it has open.
	pub( crate ) fn asker( &self ) -> Asker {
		Asker::of( self.account )
	}

	/// Makes one that reaches nothing.
	#[ cfg( test ) ]
	pub( crate ) fn nothing( instance: Uuid , account: Uuid ) -> Self {
		let ( name , repo ) = ( "test/pages/one".to_owned() , "test".to_owned() );
		Self { name , repo , ..Self::of_host( instance , account ) }
	}

	/// For what the host does by itself, with nothing listed yet.
	pub( crate ) fn of_host( instance: Uuid , account: Uuid ) -> Self {
		Self {
			instance ,
			account ,
			app: Uuid( [ 0; 16 ] ) ,
			collections: BTreeMap::new() ,
			lambdas: BTreeSet::new() ,
			piece: Uuid( [ 0; 16 ] ) ,
			name: "host".to_owned() ,
			repo: String::new() ,
			trial: None ,
			secrets: BTreeSet::new() ,
			accounts: BTreeMap::new() ,
			run: None ,
			is_keyed: false ,
			keyed: None ,
			ending: Ending::default() ,
			visit: None ,
			key: None ,
			alone: None ,
			is_tight: false ,
			opener: None ,
			fetcher: None ,
		}
	}
}

/// Who sent a request, once that is proven.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Caller {
	/// They can be signed in all the same.
	Anyone( Option<SignedIn> ) ,
	Session( SignedIn ) ,
	Page( Arc<Reach> ) ,
	Lambda( Arc<Reach> ) ,
	Visitor( Arc<Reach> ) ,
	Key( Arc<Reach> ) ,
}

impl Caller {
	#[ must_use ]
	pub fn kind( &self ) -> Kind {
		match self {
			Self::Anyone( _ ) => Kind::Anyone ,
			Self::Session( _ ) => Kind::Session ,
			Self::Page( _ ) => Kind::Page ,
			Self::Lambda( _ ) => Kind::Lambda ,
			Self::Visitor( _ ) => Kind::Visitor ,
			Self::Key( _ ) => Kind::Key ,
		}
	}

	/// Whether it is a page, with a shell around it that opens what is sealed.
	#[ must_use ]
	pub fn is_page( &self ) -> bool {
		matches!( self , Self::Page( _ ) | Self::Visitor( _ ) )
	}
}

/// Knows the keys and cookies the host has given out.
pub trait Callers: Send + Sync {
	/// Finds a page or lambda.
	///
	/// # Errors
	///
	/// `key_expired` for any key that is not good, whatever is wrong with it. A page
	/// key is good only through a connection of the session it was made for.
	fn by_key( &self , key: &str , came: Came ) -> Result<Caller , Failure>;

	/// Finds who is signed in with a cookie, if anyone is. At any address but the one
	/// it was given at, it is worth nothing.
	///
	/// # Errors
	///
	/// Those of the disk.
	fn by_cookie( &self , cookie: &str , site: &Site ) -> Result<Option<SignedIn>>;

	/// Finds the key that a session's device signs with. There is none if the session
	/// has ended or was made without one.
	///
	/// # Errors
	///
	/// Those of the disk.
	fn device_of( &self , session: Uuid ) -> Result<Option<SignPublicKey>>;

	/// Finds the key that a browser signed with whose cookie this was, if somebody removed it.
	///
	/// # Errors
	///
	/// Those of the disk.
	fn removed_device( &self , _cookie: &str , _site: &Site ) -> Result<Option<SignPublicKey>> {
		Ok( None )
	}

	/// Whether the account that a key acts for has a role that may use a verb.
	///
	/// # Errors
	///
	/// `read_only` if it has not, and those of the disk.
	fn check_role( &self , reach: &Reach , verb: &str , changes: bool ) -> Result<()>;

	/// Counts a request of a page, and says how long to wait if its account has sent too many.
	///
	/// # Errors
	///
	/// Those of the disk.
	fn take_request( &self , reach: &Reach ) -> Result<Option<Duration>>;

	/// The same for a request that came through a link. It counts for the visitor's address and
	/// this link.
	fn take_visit( &self , link: Uuid , visitor: &str ) -> Option<Duration>;

	/// The same for a request of the shell, which counts for the person.
	fn take_shell_request( &self , signed_in: &SignedIn ) -> Option<Duration>;

	/// Refuses a verb of the shell to someone who first has to set up a second way to sign in.
	///
	/// # Errors
	///
	/// `no_second`, and those of the disk.
	fn check_second( &self , signed_in: &SignedIn , verb: &str ) -> Result<()>;

	/// Refuses what has to wait while the host is maintained.
	///
	/// # Errors
	///
	/// `read_only_now` or `closed_now`, and those of the disk.
	fn check_maintenance( &self , _caller: &Caller , _verb: &Verb ) -> Result<()> {
		Ok( () )
	}

	/// Hears how each call ended that got as far as its verb.
	fn ended( &self , _id: Uuid , _caller: &Caller , _failure: Option<&Failure> ) {}

	/// Whether the token belongs to the session.
	fn good_csrf( &self , signed_in: &SignedIn , token: &str ) -> bool;

	/// Whether setup is finished.
	fn is_set_up( &self ) -> bool;
}

/// One use of a verb.
#[ derive( Debug ) ]
pub struct Call {
	pub request_id: Uuid ,
	/// Saved with every change the call makes.
	pub action_id: Uuid ,
	pub about: About ,
	pub caller: Caller ,
	/// The address that it was sent to.
	pub site: Site ,
	/// The sign-in cookie as it was sent, or nothing.
	pub cookie: String ,
	/// What the browser says about where it came from.
	pub origin: Option<String> ,
	/// The hash of the sealed connection it came through, if it did.
	pub handshake: Option<[ u8; 32 ]> ,
	/// What the browser calls itself. It can be any text.
	pub browser: String ,
	/// Where it came from, as far as requests are counted by that.
	pub visitor: String ,
	/// When whatever takes long has to stop.
	pub deadline: Option<Timestamp> ,
	/// For the verb to fill in: the browser's new sign-in cookie, or an empty text
	/// to remove the one it has.
	pub set_cookie: Option<Cookie> ,
	/// What the memory for the request counts toward, besides its share.
	pub part: Option<Part> ,
	/// For a verb that takes long to leave.
	pub seat: Seat ,
	/// The memory that the result takes.
	pub held: Mutex<Held> ,
	/// What keeps the result, if the request has an idempotency key.
	pub retry: Option<Retry> ,
	/// What came with the request, as in [`super::Sent`].
	pub came_beside: Option<Vec<u8>> ,
	/// For the verb to fill in, if something came or could have come with the request.
	pub gives_beside: Option<Beside> ,
	/// Whether more can follow after the answer.
	pub can_follow: bool ,
	/// For the verb to fill in: whether the result is the ID of a job that has begun.
	pub is_job: bool ,
}

impl Call {
	/// Makes one for what the host does by itself, with this reach.
	#[ must_use ]
	pub( crate ) fn by_host( reach: Arc<Reach> ) -> Self {
		Self {
			request_id: Uuid::random() ,
			action_id: Uuid::random() ,
			about: About::default() ,
			caller: Caller::Page( reach ) ,
			// It is no site, so nothing that names one can be right.
			site: Site::main( String::new() ) ,
			cookie: String::new() ,
			origin: None ,
			handshake: None ,
			browser: String::new() ,
			visitor: String::new() ,
			deadline: None ,
			set_cookie: None ,
			part: None ,
			seat: Seat::default() ,
			held: Mutex::new( Held::of( Share::Answers ) ) ,
			retry: None ,
			came_beside: None ,
			gives_beside: None ,
			can_follow: false ,
			is_job: false ,
		}
	}

	/// Makes one for a part of a page's request that is an action of its own. The fields have what a
	/// request says of that.
	///
	/// # Errors
	///
	/// `bad_request` if one of them is wrong.
	pub( crate ) fn part_of(
		whole: &Self ,
		reach: &Arc<Reach> ,
		fields: &mut Object ,
	) -> Result<Self , Failure> {
		let ( action_id , about ) = take_action( fields , &whole.browser )?;
		Ok( Self {
			action_id ,
			about ,
			deadline: whole.deadline ,
			part: whole.part.clone() ,
			..Self::by_host( Arc::clone( reach ) )
		})
	}

	/// Takes the memory for one more doc of the result, whose text has this size. It needs it
	/// three times: as values, as text and sealed.
	///
	/// # Errors
	///
	/// `too_many_requests` if other answers have it.
	pub fn hold( &self , doc: &Json , size: u64 ) -> Result<() , Failure> {
		let bytes = usize::try_from( size ).unwrap_or( usize::MAX ).saturating_mul( 3 );
		let mut held = self.held.lock().unwrap_or_else( PoisonError::into_inner );
		let fits = held.grow( bytes.saturating_add( doc.takes() ) );
		fits.then_some( () ).ok_or_else( Failure::no_room )
	}

	/// Keeps the memory of a result that was read from text of this size.
	///
	/// # Errors
	///
	/// As `hold`.
	pub fn keep( &self , result: Held , size: usize ) -> Result<() , Failure> {
		let mut held = self.held.lock().unwrap_or_else( PoisonError::into_inner );
		held.join( result );
		held.grow( size.saturating_mul( 3 ) ).then_some( () ).ok_or_else( Failure::no_room )
	}

	/// Who is signed in.
	///
	/// # Errors
	///
	/// `not_signed_in` if nobody is.
	pub fn signed_in( &self ) -> Result<SignedIn , Failure> {
		match self.caller {
			Caller::Session( signed_in ) | Caller::Anyone( Some( signed_in ) ) => Ok( signed_in ) ,
			_ => Err( Failure::not_signed_in() ) ,
		}
	}

	/// What the caller's key reaches.
	///
	/// # Errors
	///
	/// `not_allowed` if it has none.
	pub fn reach( &self ) -> Result<&Reach , Failure> {
		self.caller.reach()
	}
}

impl Caller {
	/// What its key reaches.
	///
	/// # Errors
	///
	/// `not_allowed` if it has none.
	pub fn reach( &self ) -> Result<&Reach , Failure> {
		match self {
			Self::Page( reach )
			| Self::Lambda( reach )
			| Self::Visitor( reach )
			| Self::Key( reach ) => Ok( reach ) ,
			_ => Err( Failure::not_allowed( "Only a page or a lambda can do that." ) ) ,
		}
	}

	/// The same, to be kept for longer than the call.
	#[ must_use ]
	pub fn reach_arc( &self ) -> Option<&Arc<Reach>> {
		match self {
			Self::Page( reach )
			| Self::Lambda( reach )
			| Self::Visitor( reach )
			| Self::Key( reach ) => Some( reach ) ,
			_ => None ,
		}
	}
}

/// What a verb was sent. A key that the verb does not ask for is ignored, and a
/// null is the same as leaving the key out.
#[ derive( Clone , Debug , Default ) ]
pub struct Input( pub( super ) Object );

impl From<Object> for Input {
	fn from( object: Object ) -> Self {
		Self( object )
	}
}

impl Input {
	/// How long all texts and numbers in it are together, in bytes.
	#[ must_use ]
	pub fn texts( &self ) -> usize {
		self.0.values().map( Json::texts ).sum()
	}

	/// Writes all of it but some values.
	#[ must_use ]
	pub fn text_without( &self , names: &[ &str ] ) -> String {
		let rest = self.0.iter().filter( |( key , _ )| !names.contains( &key.as_str() ) );
		rest.map( |( key , value )| format!( "{}:{value}," , Json::from( key.as_str() ) ) ).collect()
	}

	/// Gives what was sent, also if it is null.
	#[ must_use ]
	pub fn given( &self , name: &str ) -> Option<&Json> {
		self.0.get( name )
	}

	/// Gives any value, if it is there.
	#[ must_use ]
	pub fn value( &self , name: &str ) -> Option<&Json> {
		self.0.get( name ).filter( |value| **value != Json::Null )
	}

	/// Reads a text that has to be there.
	///
	/// # Errors
	///
	/// `bad_input` if it is not.
	pub fn text( &self , name: &str ) -> Result<&str , Failure> {
		self.optional_text( name )?.ok_or_else( || missing( name ) )
	}

	/// Reads a text, if it is there.
	///
	/// # Errors
	///
	/// `bad_input` if it is something else.
	pub fn optional_text( &self , name: &str ) -> Result<Option<&str> , Failure> {
		match self.value( name ) {
			None => Ok( None ) ,
			Some( Json::Text( text ) ) => Ok( Some( text ) ) ,
			Some( _ ) => Err( Failure::bad_input( name , &format!( "{name} must be a text." ) ) ) ,
		}
	}

	/// Reads a yes or no. Without one it is no.
	///
	/// # Errors
	///
	/// `bad_input` if it is something else.
	pub fn flag( &self , name: &str ) -> Result<bool , Failure> {
		match self.value( name ) {
			None => Ok( false ) ,
			Some( Json::Bool( yes ) ) => Ok( *yes ) ,
			Some( _ ) => Err( Failure::bad_input( name , &format!( "{name} must be true or false." ) ) ) ,
		}
	}

	/// Reads a whole number that is not negative, if it is there.
	///
	/// # Errors
	///
	/// `bad_input` if it is something else.
	pub fn optional_number( &self , name: &str ) -> Result<Option<u64> , Failure> {
		let number = match self.value( name ) {
			None => return Ok( None ) ,
			Some( Json::Number( digits ) ) => digits.parse().ok() ,
			Some( _ ) => None ,
		};
		let wrong = || Failure::bad_input( name , &format!( "{name} must be a whole number." ) );
		number.map( Some ).ok_or_else( wrong )
	}

	/// Reads an object that has to be there.
	///
	/// # Errors
	///
	/// `bad_input` if it is not.
	pub fn object( &self , name: &str ) -> Result<&Object , Failure> {
		match self.value( name ) {
			None => Err( missing( name ) ) ,
			Some( Json::Object( object ) ) => Ok( object ) ,
			Some( _ ) => Err( Failure::bad_input( name , &format!( "{name} must be an object." ) ) ) ,
		}
	}

	/// Reads an object, if it is there.
	///
	/// # Errors
	///
	/// `bad_input` if it is something else.
	pub fn optional_object( &self , name: &str ) -> Result<Option<&Object> , Failure> {
		if self.value( name ).is_none() { Ok( None ) } else { self.object( name ).map( Some ) }
	}

	/// Reads a list that has to be there.
	///
	/// # Errors
	///
	/// `bad_input` if it is not.
	pub fn list( &self , name: &str ) -> Result<&[ Json ] , Failure> {
		self.optional_list( name )?.ok_or_else( || missing( name ) )
	}

	/// Reads a list of texts, if it is there.
	///
	/// # Errors
	///
	/// `bad_input` if it is something else.
	pub fn optional_texts( &self , name: &str ) -> Result<Option<Vec<String>> , Failure> {
		let Some( list ) = self.optional_list( name )? else { return Ok( None ) };
		let read = |one: &Json| match one {
			Json::Text( text ) => Ok( text.clone() ) ,
			_ => Err( Failure::bad_input( name , &format!( "{name} must have only texts." ) ) ) ,
		};
		list.iter().map( read ).collect::<Result<_ , _>>().map( Some )
	}

	/// Reads a list, if it is there.
	///
	/// # Errors
	///
	/// `bad_input` if it is something else.
	pub fn optional_list( &self , name: &str ) -> Result<Option<&[ Json ]> , Failure> {
		match self.value( name ) {
			None => Ok( None ) ,
			Some( Json::List( list ) ) => Ok( Some( list ) ) ,
			Some( _ ) => Err( Failure::bad_input( name , &format!( "{name} must be a list." ) ) ) ,
		}
	}

	/// Reads a list of objects that has to be there.
	///
	/// # Errors
	///
	/// `bad_input` if it is not.
	pub fn objects( &self , name: &str ) -> Result<Vec<Self> , Failure> {
		let wrong = || Failure::bad_input( name , &format!( "{name} must be a list of objects." ) );
		let read = |value: &Json| match value {
			Json::Object( object ) => Ok( Self( object.clone() ) ) ,
			_ => Err( wrong() ) ,
		};
		self.list( name )?.iter().map( read ).collect()
	}
}

fn missing( name: &str ) -> Failure {
	Failure::bad_input( name , &format!( "{name} is missing." ) )
}

/// Knows the API keys. What each may do is decided here with every request.
pub trait ByApiKey: Send + Sync {
	/// Whose key it is, before anything that was sent with it is read. The key stands in the place of a
	/// session.
	fn whose( &self , key: &str ) -> Option<SignedIn>;

	/// Whether an app lists a client that runs there.
	fn has_client_at( &self , _origin: &str ) -> bool {
		false
	}

	/// Who a key stands for in a request.
	///
	/// # Errors
	///
	/// If it does not work, or not for this.
	fn by_api_key( &self , key: &str , asked: &AskedByKey<'_> ) -> Result<Caller>;
}

/// What somebody wants with an API key.
#[ derive( Clone , Copy ) ]
pub struct AskedByKey<'a> {
	pub verb: &'a Verb ,
	/// If the key has several.
	pub account: Option<Uuid> ,
	pub input: &'a Input ,
	pub came: Came ,
	/// What the browser says about where it came from, if it was one.
	pub origin: Option<&'a str> ,
	/// Whether that is this host itself.
	pub is_own_origin: bool ,
}

/// The verbs of the shell that a connector can use for the owner, if that was ticked for it. None
/// of them makes a key, shows a secret or decides how docs are encrypted.
pub( crate ) const AS_OWNER: &[ &str ] = &[
	"apps.all" ,
	"apps.look" ,
	"apps.save" ,
	"attention.list" ,
	"collections.all" ,
	"collections.look" ,
	"collections.save" ,
	"instances.all" ,
	"logs.read" ,
	"logs.sources" ,
	"members.list" ,
];

/// Every verb that an API key can use, as far as the key itself allows it. They are all here, so
/// that none is open to keys only because it is to pages.
pub( crate ) const FOR_KEYS: &[ &str ] = &[
	"actions.list" ,
	"actions.look_back" ,
	"actions.next" ,
	"actions.redo" ,
	"actions.undo" ,
	"docs.add_to_list" ,
	"docs.add_to_number" ,
	"docs.batch" ,
	"docs.changes" ,
	"docs.copies" ,
	"docs.create" ,
	"docs.delete" ,
	"docs.get" ,
	"docs.go_back" ,
	"docs.list" ,
	"docs.purge" ,
	"docs.query" ,
	"docs.remove" ,
	"docs.remove_from_list" ,
	"docs.replace" ,
	"docs.restore" ,
	"docs.set" ,
	"docs.since" ,
	"docs.trash" ,
	"files.cancel" ,
	"files.delete" ,
	"files.details" ,
	"files.finish" ,
	"files.list" ,
	"files.purge" ,
	"files.read" ,
	"files.rename" ,
	"files.restore" ,
	"files.send" ,
	"files.start" ,
	"files.trash" ,
	"groups.list" ,
	"host.describe" ,
	"lambdas.call" ,
	"lambdas.cancel" ,
	"lambdas.describe" ,
	"lambdas.follow" ,
	"lambdas.jobs" ,
	"lambdas.log" ,
	"lambdas.result" ,
	"lambdas.start" ,
	"lambdas.status" ,
	"notices.send" ,
	"people.find" ,
	"people.me" ,
	// Only for a key that was made for it, and that can do nothing else.
	"releases.list" ,
	"schedules.delete" ,
	"schedules.list" ,
	"schedules.pause" ,
	"schedules.resume" ,
	"schedules.run" ,
	"schedules.save" ,
];

/// What the registry knows about one verb.
#[ derive( Clone , Copy , Debug ) ]
pub struct Verb {
	pub name: &'static str ,
	/// Every kind of caller that may use it.
	pub callers: &'static [ Kind ] ,
	/// Whether it changes something. With a cookie, it then needs a CSRF token.
	pub changes: bool ,
	/// Whether a session can use it while setup is not finished. What is for
	/// anyone always works.
	pub before_setup: bool ,
}

impl Verb {
	#[ must_use ]
	pub fn is_for( &self , kind: Kind ) -> bool {
		if kind == Kind::Key {
			return FOR_KEYS.contains( &self.name );
		}
		self.callers.contains( &kind )
	}
}

type Work = dyn Fn( &mut Call , &Input ) -> Result<Json> + Send + Sync;

pub( super ) struct Registered {
	pub verb: Verb ,
	pub run: Box<Work> ,
}

/// The sizes a caller has to keep to.
#[ derive( Clone , Copy , Debug ) ]
pub struct Limits {
	/// In bytes.
	pub doc: u64 ,
	/// In bytes.
	pub call: u64 ,
	/// In changes.
	pub batch: u64 ,
	/// One piece of a file, in bytes.
	pub piece: u64 ,
}

/// Holds every verb. It is filled at the start and only read after.
#[ derive( Default ) ]
pub struct Registry( pub( super ) BTreeMap<&'static str , Registered> );

/// What this host can do besides what every host can.
const FEATURES: &[ &str ] = &[
	"api-keys" ,
	"clients" ,
	"connected-accounts" ,
	"copies" ,
	"descriptions" ,
	"end-to-end" ,
	"files" ,
	"history" ,
	"jobs" ,
	"keyed-calls" ,
	"links" ,
	"live" ,
	"locks" ,
	"nested-calls" ,
	"notifications" ,
	"pieces" ,
	"query" ,
	"retry-keys" ,
	"schedules" ,
	"services" ,
	"shortcuts" ,
	"streams" ,
	"themes" ,
	"trash" ,
	"undo" ,
	"webhooks" ,
];

impl Registry {
	/// Adds a verb. An error of `run` that is not a `Failure` reaches the log only,
	/// and the caller gets `host_failed`.
	///
	/// # Panics
	///
	/// If its name is not good or is taken, so that the host does not start with a
	/// mistake in it.
	pub fn add(
		&mut self ,
		verb: Verb ,
		run: impl Fn( &mut Call , &Input ) -> Result<Json> + Send + Sync + 'static ,
	) {
		assert!( is_verb_name( verb.name ) && !verb.callers.is_empty() , "{} is wrong" , verb.name );
		let old = self.0.insert( verb.name , Registered { verb , run: Box::new( run ) } );
		assert!( old.is_none() , "{} is there twice" , verb.name );
	}

	/// Adds `host.describe`, which tells a caller what this host can do for it. It
	/// has to be the last one, because it lists the others.
	pub fn add_describe( &mut self , limits: Limits ) {
		const CALLERS: &[ Kind ] = &[ Kind::Page , Kind::Lambda , Kind::Visitor ];
		let name = "host.describe";
		let mut verbs: Vec<Verb> = self.0.values().map( |registered| registered.verb ).collect();
		let verb = Verb { name , callers: CALLERS , changes: false , before_setup: false };
		verbs.push( verb );
		verbs.sort_by_key( |verb| verb.name );
		self.add( verb , move |call , _| {
			let kind = call.caller.kind();
			let names = verbs.iter().filter( |verb| verb.is_for( kind ) ).map( |verb| verb.name );
			Ok( Json::object( [
				( "verbs" , names.collect::<Vec<_>>().into() ) ,
				(
					"limits" ,
					Json::object( [
						( "doc" , limits.doc.into() ) ,
						( "call" , limits.call.into() ) ,
						( "batch" , limits.batch.into() ) ,
						( "piece" , limits.piece.into() ) ,
					]) ,
				) ,
				( "undoes" , TAKEN_BACK.to_vec().into() ) ,
				( "features" , FEATURES.to_vec().into() ) ,
			]))
		});
	}

	pub( super ) fn find( &self , name: &str ) -> Option<&Registered> {
		self.0.get( name )
	}
}

/// Whether it is written as `group.name`, in lowercase and with `_` between words.
pub( super ) fn is_verb_name( name: &str ) -> bool {
	let word = |word: &str| {
		word.starts_with( |letter: char| letter.is_ascii_lowercase() )
			&& word.bytes().all( |byte| matches!( byte , b'a'..=b'z' | b'_' ) )
	};
	name.split_once( '.' ).is_some_and( |( group , name )| word( group ) && word( name ) )
}
