use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

use crate::encryption::Uuid;
use crate::json::{ Json , Object };

/// An error as the caller sees it. Its message is one plain sentence for a person,
/// and never holds a path, a secret or anything from inside.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Failure {
	pub status: u16 ,
	/// The host's own ones are fixed. A lambda can give any.
	pub code: Cow<'static , str> ,
	pub message: String ,
	pub source: &'static str ,
	pub details: Object ,
	/// In whole seconds.
	pub retry_after: Option<u64> ,
	/// Whether the log leaves out the code.
	pub hides_code: bool ,
}

impl fmt::Display for Failure {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "{}: {}" , self.code , self.message )
	}
}

impl std::error::Error for Failure {}

impl Failure {
	fn new( status: u16 , code: &'static str , message: &str ) -> Self {
		let ( code , message , details ) = ( code.into() , message.to_owned() , Object::new() );
		Self {
			status ,
			code ,
			message ,
			source: "host" ,
			details ,
			retry_after: None ,
			hides_code: false ,
		}
	}

	/// Adds one of the details.
	#[ must_use ]
	pub fn with( mut self , name: &str , value: impl Into<Json> ) -> Self {
		self.details.insert( name.to_owned() , value.into() );
		self
	}

	/// An error that a lambda gave itself.
	#[ must_use ]
	pub fn by_lambda( status: u16 , code: String , message: String , details: Object ) -> Self {
		let code = code.into();
		Self {
			status ,
			code ,
			message ,
			source: "lambda" ,
			details ,
			retry_after: None ,
			hides_code: false ,
		}
	}

	/// Reads one that `to_json` wrote. There is none if it is not whole.
	pub( crate ) fn read( status: u16 , mut error: Object ) -> Option<Self> {
		let mut text = |name| match error.remove( name ) {
			Some( Json::Text( text ) ) => Some( text ) ,
			_ => None ,
		};
		let ( code , message , source ) = ( text( "code" )? , text( "message" )? , text( "source" )? );
		let details = match error.remove( "details" ) {
			Some( Json::Object( details ) ) => details ,
			_ => Object::new() ,
		};
		let source = if source == "lambda" { "lambda" } else { "host" };
		Some( Self { source , ..Self::by_lambda( status , code , message , details ) } )
	}

	/// Keeps a code that a lambda made up out of the log.
	#[ must_use ]
	pub fn hide_code( self ) -> Self {
		Self { hides_code: matches!( self.code , Cow::Owned( _ ) ) , ..self }
	}

	/// The code as the log has it.
	#[ must_use ]
	pub fn logged_code( &self ) -> &str {
		if self.hides_code { "lambda_error" } else { &self.code }
	}

	/// Says that the lambda is to blame, and not the host.
	#[ must_use ]
	pub fn from_lambda( self ) -> Self {
		Self { source: "lambda" , ..self }
	}

	/// For something that is not a valid request at all.
	#[ must_use ]
	pub fn bad_request( message: &str ) -> Self {
		Self::new( 400 , "bad_request" , message )
	}

	/// For a field that a verb refuses.
	#[ must_use ]
	pub fn bad_input( field: &str , message: &str ) -> Self {
		Self::new( 400 , "bad_input" , message ).with( "field" , field )
	}

	/// For a query that would have to open too many docs. It names the field that needs an
	/// index.
	#[ must_use ]
	pub fn needs_index( field: &str ) -> Self {
		let message =
			format!( "The collection is too large to look through without an index of {field}." );
		Self::new( 400 , "needs_index" , &message ).with( "field" , field )
	}

	#[ must_use ]
	pub fn not_supported( message: &str ) -> Self {
		Self::new( 400 , "not_supported" , message )
	}

	#[ must_use ]
	pub fn not_signed_in() -> Self {
		Self::new( 401 , "not_signed_in" , "You are not signed in." )
	}

	/// For a sign-in that is right as far as it goes, and needs a code or a passkey too. It says
	/// which of the two the person has. Nothing is used up.
	#[ must_use ]
	pub fn second_needed( has_codes: bool , has_passkey: bool ) -> Self {
		Self::new( 401 , "second_needed" , "This needs a code or a passkey too." )
			.with( "codes" , has_codes )
			.with( "passkey" , has_passkey )
	}

	/// For someone who is signed in and has to have a second way to show who they are.
	#[ must_use ]
	pub fn no_second() -> Self {
		Self::new( 403 , "no_second" , "First set up codes or a passkey." )
	}

	/// For a code that is wrong, too old or was used.
	#[ must_use ]
	pub fn bad_code() -> Self {
		Self::new( 400 , "bad_code" , "That code does not work." )
	}

	/// After too many wrong codes, passwords or PINs. None is looked at until then.
	#[ must_use ]
	pub fn codes_locked( wait: Duration ) -> Self {
		let message =
			"There were too many wrong tries. Wait a while, or ask an admin to end the wait.";
		Self {
			code: "codes_locked".into() ,
			message: message.to_owned() ,
			..Self::too_many_requests( wait )
		}
	}

	/// The one answer for a name that nobody has, and for a wrong password or PIN.
	#[ must_use ]
	pub fn bad_password() -> Self {
		Self::new( 400 , "bad_password" , "That name does not go with that password or PIN." )
	}

	/// The one answer for a key that is unknown, ended or expired.
	#[ must_use ]
	pub fn key_expired() -> Self {
		Self::new( 401 , "key_expired" , "The key has ended." )
	}

	/// The one answer for an API key that is wrong, stopped or over.
	#[ must_use ]
	pub fn key_ended() -> Self {
		Self::new( 401 , "key_ended" , "This API key does not work, or it has ended." )
	}

	/// For what an API key is not for.
	#[ must_use ]
	pub fn key_not_allowed( message: &str ) -> Self {
		Self::new( 403 , "key_not_allowed" , message )
	}

	/// For a key with several accounts, when a request does not say which.
	#[ must_use ]
	pub fn needs_account() -> Self {
		Self::new( 400 , "needs_account" , "This key is for several accounts, so say which." )
	}

	/// The answer when a sealed connection is not there any more. It goes back in the
	/// open, so it says nothing about why.
	#[ must_use ]
	pub fn connection_ended() -> Self {
		Self::new( 401 , "connection_ended" , "The sealed connection has ended." )
	}

	/// For a secret that did not come through a sealed connection.
	#[ must_use ]
	pub fn not_sealed() -> Self {
		Self::new( 403 , "not_sealed" , "This has to come through a sealed connection." )
	}

	#[ must_use ]
	pub fn bad_signature() -> Self {
		Self::new( 403 , "bad_signature" , "The signature does not hold." )
	}

	#[ must_use ]
	pub fn not_allowed( message: &str ) -> Self {
		Self::new( 403 , "not_allowed" , message )
	}

	/// For someone who can only look.
	#[ must_use ]
	pub fn read_only() -> Self {
		Self::new( 403 , "read_only" , "You can only read here." )
	}

	/// For someone who may manage people, but not these or not this way.
	#[ must_use ]
	pub fn role_too_low() -> Self {
		Self::new( 403 , "role_too_low" , "Your role is not high enough for this." )
	}

	/// For someone whose end date in an instance has come.
	#[ must_use ]
	pub fn place_ended() -> Self {
		Self::new( 401 , "place_ended" , "Your time in this instance is over. Ask an admin." )
	}

	/// For a collection or lambda that the page or lambda does not list.
	#[ must_use ]
	pub fn not_listed( name: &str ) -> Self {
		let message = format!( "This page or lambda does not list {name}." );
		Self::new( 403 , "not_listed" , &message ).with( "name" , name )
	}

	/// For a lambda that passes on a doc that it cannot open itself.
	#[ must_use ]
	pub fn no_key_to_pass() -> Self {
		Self::not_allowed( "This lambda cannot open one of these docs, so it cannot pass it on." )
	}

	/// For a change to a doc that the host cannot open. A page never sees it, because
	/// the shell makes such changes itself.
	#[ must_use ]
	pub fn end_to_end() -> Self {
		Self::new( 409 , "end_to_end" , "The host cannot open these docs." )
	}

	/// For something that the owner's pick for the host, the instance or the person leaves no room
	/// for.
	#[ must_use ]
	pub fn pick_not_allowed( message: &str ) -> Self {
		Self::new( 403 , "pick_not_allowed" , message )
	}

	/// For a lambda that was not given the key of a doc.
	#[ must_use ]
	pub fn no_key( id: &str ) -> Self {
		Self::new( 403 , "no_key" , "This lambda was not given that doc." ).with( "id" , id )
	}

	#[ must_use ]
	pub fn wrong_origin() -> Self {
		Self::new( 403 , "wrong_origin" , "The request came from another site." )
	}

	#[ must_use ]
	pub fn bad_csrf() -> Self {
		Self::new( 403 , "bad_csrf" , "The page is out of date. Load it again." )
	}

	#[ must_use ]
	pub fn not_found( message: &str ) -> Self {
		Self::new( 404 , "not_found" , message )
	}

	#[ must_use ]
	pub fn unknown_verb() -> Self {
		Self::new( 404 , "unknown_verb" , "The host has no such verb." )
	}

	#[ must_use ]
	pub fn not_post() -> Self {
		Self::new( 405 , "not_post" , "This address takes only POST." )
	}

	#[ must_use ]
	pub fn gone_for_good() -> Self {
		Self::new( 410 , "gone_for_good" , "This was deleted for good." )
	}

	/// For something of the owner's that has to be asked first.
	#[ must_use ]
	pub fn not_sure( message: &str ) -> Self {
		Self::new( 409 , "not_sure" , message )
	}

	#[ must_use ]
	pub fn nothing_to_undo() -> Self {
		Self::new( 409 , "nothing_to_undo" , "There is nothing to take back or to do again." )
	}

	/// Whoever can only change a doc leaves it to the trash.
	#[ must_use ]
	pub fn not_for_good() -> Self {
		let message =
			"Only the owner of the doc or somebody who manages it can delete it for good.";
		Self::not_allowed( message )
	}

	/// For an action that did more than change docs and files.
	#[ must_use ]
	pub fn cannot_undo() -> Self {
		Self::new( 409 , "cannot_undo" , "This cannot be taken back." )
	}

	/// For a moment that the host does not know enough about any more.
	#[ must_use ]
	pub fn not_kept() -> Self {
		Self::new( 410 , "not_kept" , "What was there then is not kept any more." )
	}

	/// For settings that cannot go back as they are, with the reason.
	#[ must_use ]
	pub fn not_possible( message: &str ) -> Self {
		Self::new( 409 , "not_possible" , message )
	}

	/// Gives what someone else changed since.
	#[ must_use ]
	pub fn clashes( clashes: Vec<Json> ) -> Self {
		Self::new( 412 , "changed" , "Something of this was changed since." )
			.with( "clashes" , Json::List( clashes ) )
	}

	#[ must_use ]
	pub fn id_taken() -> Self {
		Self::new( 409 , "id_taken" , "There is already a doc with this ID." )
	}

	/// Gives the revision the doc has now, or none if there is no such doc.
	#[ must_use ]
	pub fn changed( revision: Option<u64> ) -> Self {
		let failure = Self::new( 412 , "changed" , "The doc changed since it was read." );
		match revision {
			Some( revision ) => failure.with( "revision" , revision ) ,
			None => failure ,
		}
	}

	/// For a doc that is on its way to another place right now.
	#[ must_use ]
	pub fn moving() -> Self {
		let message = "This is being moved to another place. Try again in a moment.";
		Self { retry_after: Some( 1 ) , ..Self::new( 503 , "moving" , message ) }
	}

	/// For a place that something else is moved from or to already.
	#[ must_use ]
	pub fn is_moving() -> Self {
		Self::new( 409 , "is_moving" , "This is being moved already." )
	}

	/// For somebody whom the owner does not let send copies to another instance.
	#[ must_use ]
	pub fn mirrors_off() -> Self {
		let message = "The owner has to switch on copies between instances for both people.";
		Self::new( 403 , "mirrors_off" , message )
	}

	/// For a change of a doc that only follows somebody else's.
	#[ must_use ]
	pub fn mirrored() -> Self {
		let message =
			"This doc follows the one of somebody else. Make a copy of it to change that.";
		Self::new( 403 , "mirrored" , message )
	}

	/// For a change of many people that would not do any more what its preview said.
	#[ must_use ]
	pub fn other_outcome() -> Self {
		Self::new( 409 , "changed" , "Something changed since the preview. Look at it again." )
	}

	/// For a doc that was signed with an old key of the account. Gives the number of the
	/// newest.
	#[ must_use ]
	pub fn other_account_key( newest: u64 ) -> Self {
		Self::new( 412 , "changed" , "The account has another key now." ).with( "key_number" , newest )
	}

	/// For a change of the owner's list that another device got ahead of.
	#[ must_use ]
	pub fn list_changed() -> Self {
		Self::new( 412 , "changed" , "Another device changed the list of devices first." )
	}

	/// For a list of people that somebody else changed first.
	#[ must_use ]
	pub fn sharing_changed() -> Self {
		Self::new( 412 , "changed" , "Somebody else changed who is on this list first." )
	}

	/// For a secret that was sealed to an old key of a member.
	#[ must_use ]
	pub fn other_member_key( member: Uuid ) -> Self {
		Self::new( 412 , "changed" , "Somebody on the list has another key now." )
			.with( "member" , member )
	}

	#[ must_use ]
	pub fn bad_list( message: &str ) -> Self {
		Self::new( 400 , "bad_list" , message )
	}

	/// For a list that nobody could change any more.
	#[ must_use ]
	pub fn last_manager() -> Self {
		let message =
			"Somebody has to be left who manages this. Give that right to someone first.";
		Self::new( 409 , "last_manager" , message )
	}

	/// For a new doc that has to go to a group, and nobody said to which.
	#[ must_use ]
	pub fn needs_group( message: &str ) -> Self {
		Self::new( 400 , "needs_group" , message )
	}

	/// For a change where only some lambdas write.
	#[ must_use ]
	pub fn only_lambdas( collection: &str ) -> Self {
		let message =
			format!( "Only the lambdas that {collection} lists can change something there." );
		Self::new( 403 , "only_lambdas" , &message )
	}

	/// For a collection that takes as much as its settings let it.
	#[ must_use ]
	pub fn collection_full( limit: u64 ) -> Self {
		let message = "There is no room left in this collection.";
		Self::new( 507 , "collection_full" , message ).with( "limit" , limit )
	}

	/// For someone who can only put something at the end.
	#[ must_use ]
	pub fn add_only() -> Self {
		Self::new( 403 , "add_only" , "You can only add something here." )
	}

	/// Gives the limit and the size that was sent.
	#[ must_use ]
	pub fn too_big( limit: u64 , size: u64 ) -> Self {
		let failure = Self::new( 413 , "too_big" , "That is larger than the host takes." );
		failure.with( "limit" , limit ).with( "size" , size )
	}

	/// Says when to try again, rounded up to whole seconds.
	#[ must_use ]
	pub fn too_many_requests( wait: Duration ) -> Self {
		let mut failure =
			Self::new( 429 , "too_many_requests" , "Too many requests. Wait a moment." );
		let more = u64::from( wait.subsec_nanos() > 0 );
		failure.retry_after = Some( ( wait.as_secs() + more ).max( 1 ) );
		failure
	}

	/// For something good that there is no memory for now.
	#[ must_use ]
	pub fn no_room() -> Self {
		Self::too_many_requests( Duration::from_secs( 1 ) )
	}

	/// For a call that got no sandbox, because too much else runs.
	#[ must_use ]
	pub fn too_busy( wait: Duration ) -> Self {
		let message = "Too much is running at the moment. Try again soon.";
		Self {
			code: "too_busy".into() ,
			message: message.to_owned() ,
			..Self::too_many_requests( wait )
		}
	}

	/// For a call whose sandbox went away in the middle of it.
	#[ must_use ]
	pub fn sandbox_ended() -> Self {
		Self::new( 500 , "sandbox_ended" , "The sandbox of the lambda ended before it was done." )
	}

	#[ must_use ]
	pub fn out_of_memory() -> Self {
		let message = "The lambda needed more memory than it can have.";
		Self::new( 500 , "out_of_memory" , message ).from_lambda()
	}

	/// For a lambda that cannot be started at all now. The log says why.
	#[ must_use ]
	pub fn no_sandbox() -> Self {
		let mut failure = Self::new( 503 , "no_sandbox" , "Lambdas cannot run at the moment." );
		failure.retry_after = Some( 5 );
		failure
	}

	/// For a service that somebody has to connect first, or to allow more there.
	#[ must_use ]
	pub fn needs_connect( service: &str , missing: &[ String ] ) -> Self {
		Self::new( 403 , "needs_connect" , &format!( "{service} has to be connected first." ) )
			.with( "service" , service )
			.with( "missing" , missing.to_vec() )
	}

	/// For a key that was handed out as often today as it may be.
	#[ must_use ]
	pub fn service_limit( service: &str , most: u64 , wait: Duration ) -> Self {
		let message = format!( "The key for {service} can be used {most} times a day." );
		Self { code: "service_limit".into() , message , ..Self::too_many_requests( wait ) }
			.with( "service" , service )
	}

	/// For a service that does not answer, or not as it should.
	#[ must_use ]
	pub fn service_failed( service: &str ) -> Self {
		Self::new( 502 , "service_failed" , &format!( "{service} does not answer as it should." ) )
	}

	/// For a lambda that reaches every site, as long as nobody knows which ones are at home.
	#[ must_use ]
	pub fn home_unknown() -> Self {
		let message = "The host does not know its public address yet. Try again soon.";
		let mut failure = Self::new( 503 , "home_unknown" , message );
		failure.retry_after = Some( 30 );
		failure
	}

	/// For a lambda that is called by too many others in a row, which can be a loop.
	#[ must_use ]
	pub fn too_deep( most: usize ) -> Self {
		let message = format!( "At most {most} lambdas can call one another in a row." );
		Self::new( 409 , "too_deep" , &message ).with( "limit" , most as u64 )
	}

	/// For a chain of calls that needs more memory than there is for such calls.
	#[ must_use ]
	pub fn no_room_for_nested() -> Self {
		let message = "The lambdas that call one another need too much memory together.";
		Self::new( 503 , "no_room_for_nested" , message )
	}

	#[ must_use ]
	pub fn lock_taken( name: &str ) -> Self {
		Self::new( 409 , "lock_taken" , "Another call has the lock." ).with( "name" , name )
	}

	#[ must_use ]
	pub fn lock_lost( number: u64 ) -> Self {
		let message = "Another call can have taken the lock since.";
		Self::new( 409 , "lock_lost" , message ).with( "number" , number )
	}

	/// For a second update of a public site.
	#[ must_use ]
	pub fn update_running( wait: Duration ) -> Self {
		let message = "Another update of this site is not finished yet.";
		let wait = Some( wait.as_secs().max( 1 ) );
		Self { retry_after: wait , ..Self::new( 409 , "update_running" , message ) }
	}

	/// For an update that touches what one that waits for its time changes.
	#[ must_use ]
	pub fn update_waits( update: Uuid , path: &str ) -> Self {
		let message = "An update that waits for its time changes the same. Name it in replace.";
		Self::new( 409 , "update_waits" , message ).with( "update" , update ).with( "path" , path )
	}

	#[ must_use ]
	pub fn not_a_publisher( site: &str ) -> Self {
		let message = "This lambda cannot publish to that site from here.";
		Self::new( 403 , "not_a_publisher" , message ).with( "site" , site )
	}

	/// For a repeat that came too early.
	#[ must_use ]
	pub fn already_saved() -> Self {
		Self::new( 409 , "already_saved" , "This change was saved before." )
	}

	/// For a change that waited for so long that its ID could be forgotten.
	#[ must_use ]
	pub fn cannot_tell() -> Self {
		Self::new( 409 , "cannot_tell" , "This change can have been saved before." )
	}

	#[ must_use ]
	pub fn still_running() -> Self {
		let mut failure =
			Self::new( 409 , "still_running" , "The first request with this key still runs." );
		failure.retry_after = Some( 1 );
		failure
	}

	#[ must_use ]
	pub fn other_request() -> Self {
		let message = "The idempotency key was used for another request.";
		Self::new( 422 , "other_request" , message )
	}

	#[ must_use ]
	pub fn no_secret( name: &str ) -> Self {
		let message = format!( "The instance has no secret {name}." );
		Self::new( 404 , "no_secret" , &message ).with( "name" , name )
	}

	#[ must_use ]
	pub fn secret_not_allowed( name: &str ) -> Self {
		let message = format!( "This lambda may not open the secret {name}." );
		Self::new( 403 , "secret_not_allowed" , &message ).with( "name" , name )
	}

	/// Whether it is the lambda's own refusal, and not a fault.
	#[ must_use ]
	pub fn is_refusal( &self ) -> bool {
		matches!( self.code , Cow::Owned( _ ) ) && self.status < 500
	}

	/// Says nothing about what went wrong. The log does.
	#[ must_use ]
	pub fn host_failed() -> Self {
		Self::new( 500 , "host_failed" , "Something went wrong in the host." )
	}

	/// For a lambda that ended without an answer. The log says how.
	#[ must_use ]
	pub fn lambda_failed() -> Self {
		Self::new( 500 , "lambda_failed" , "Something went wrong in the lambda." ).from_lambda()
	}

	/// For an answer of a lambda that is not in the right form. The log says why.
	#[ must_use ]
	pub fn bad_lambda_answer() -> Self {
		let message = "The lambda gave an answer that the host cannot read.";
		Self::new( 500 , "bad_lambda_answer" , message ).from_lambda()
	}

	#[ must_use ]
	pub fn timed_out() -> Self {
		Self::new( 500 , "timed_out" , "It took too long." )
	}

	/// The answer to nearly everything until setup is finished.
	#[ must_use ]
	pub fn not_set_up() -> Self {
		let mut failure = Self::new( 503 , "not_set_up" , "This host is not set up yet." );
		failure.retry_after = Some( 60 );
		failure
	}

	/// For whoever comes while another version of the host takes over. Nothing was done.
	#[ must_use ]
	pub fn updating( wait: Duration ) -> Self {
		let message = "The host is being updated. Try again in a moment.";
		let mut failure = Self::new( 503 , "updating" , message );
		failure.retry_after = Some( wait.as_secs() );
		failure
	}

	/// For a change while the owner lets everybody only read. Nothing was done.
	#[ must_use ]
	pub fn read_only_now( wait: Duration ) -> Self {
		let message = "The host is being worked on. You can read everything, and change things once it is done.";
		let mut failure = Self::new( 503 , "read_only_now" , message );
		failure.retry_after = Some( wait.as_secs() );
		failure
	}

	/// For whoever comes while the owner has closed the host for a while. Nothing was done.
	#[ must_use ]
	pub fn closed_now( wait: Duration ) -> Self {
		let message = "The host is closed for maintenance. It opens again by itself.";
		let mut failure = Self::new( 503 , "closed_now" , message );
		failure.retry_after = Some( wait.as_secs() );
		failure
	}

	#[ must_use ]
	pub fn out_of_space() -> Self {
		Self::new( 507 , "out_of_space" , "The host has no room left to save this." )
	}

	/// For a job that is not there, or that the caller cannot see.
	#[ must_use ]
	pub fn no_job() -> Self {
		Self::new( 404 , "no_job" , "There is no such job." )
	}

	/// For the result of a job that has not ended.
	#[ must_use ]
	pub fn job_still_runs() -> Self {
		let message = "The job is not done yet.".to_owned();
		Self { message , ..Self::still_running() }
	}

	/// For the result of a job that was only kept for a while.
	#[ must_use ]
	pub fn result_gone() -> Self {
		Self::new( 410 , "result_gone" , "The result of this job is not kept any more." )
	}

	#[ must_use ]
	pub fn cancelled() -> Self {
		Self::new( 500 , "cancelled" , "The job was cancelled." )
	}

	/// For a private job that a stop of the host has ended.
	#[ must_use ]
	pub fn keys_lost() -> Self {
		let message = "Private jobs cannot go on after the host was restarted. Start it again.";
		Self::new( 500 , "keys_lost" , message )
	}

	/// For a job in which the host ended too often.
	#[ must_use ]
	pub fn host_restarted() -> Self {
		let message = "The host stopped several times while this job ran, so it was given up.";
		Self::new( 500 , "host_restarted" , message )
	}

	/// For a file that does not fit into what one person can store.
	#[ must_use ]
	pub fn storage_full( limit: u64 ) -> Self {
		let message = "There is no room left for your files.";
		Self::new( 507 , "storage_full" , message ).with( "limit" , limit )
	}

	/// For a file that is not there, or that the caller cannot see.
	#[ must_use ]
	pub fn no_file() -> Self {
		Self::new( 404 , "no_file" , "There is no such file." )
	}

	/// For a piece that does not fit into its file.
	#[ must_use ]
	pub fn bad_file( message: &str ) -> Self {
		Self::new( 400 , "bad_file" , message )
	}

	pub( crate ) fn to_json( &self ) -> Json {
		let mut object = Object::from( [
			( "code".to_owned() , self.code.as_ref().into() ) ,
			( "message".to_owned() , self.message.as_str().into() ) ,
			( "source".to_owned() , self.source.into() ) ,
		]);
		if !self.details.is_empty() {
			object.insert( "details".to_owned() , Json::Object( self.details.clone() ) );
		}
		if let Some( seconds ) = self.retry_after {
			object.insert( "retry_after".to_owned() , seconds.into() );
		}
		Json::Object( object )
	}
}
