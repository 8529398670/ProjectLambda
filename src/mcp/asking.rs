//! How a tool asks the host: as anybody with the same key would.

use std::sync::{ Arc , Mutex , PoisonError };
use std::time::{ Duration , Instant };

use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::room::{ Held , Part , Seat };
use crate::wire::{ Beside , Came , Dispatcher , Envelope , Failure , Follows , Sent , Site };

/// How long a tool waits for a lambda. Claude Code gives up after a minute, and Cloudflare ends a
/// request after 100 seconds.
const LONGEST_WAIT: Duration = Duration::from_secs( if cfg!( test ) { 2 } else { 45 } );

/// One call of a tool.
pub( super ) struct Asking {
	pub dispatcher: Arc<Dispatcher> ,
	pub key: String ,
	pub site: Site ,
	pub visitor: String ,
	/// What the history calls it.
	pub browser: String ,
	/// Everything that it changes is one thing to undo.
	pub action: Uuid ,
	pub part: Part ,
	pub turns: Vec<Arc<Semaphore>> ,
	/// The memory of what came back so far, which goes into the answer.
	pub held: Mutex<Vec<Held>> ,
}

/// The app that something is about, and the account that it is used with.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) struct Place {
	pub account: Uuid ,
	pub app: Uuid ,
}

impl Asking {
	/// Uses a verb in an app, or without one as the owner.
	pub async fn ask(
		&self ,
		place: Option<Place> ,
		verb: &str ,
		input: Json ,
	) -> Result<Json , Failure> {
		self.send( place , verb , input ).await.outcome
	}

	/// The same with everything that comes with the answer.
	pub async fn send( &self , place: Option<Place> , verb: &str , input: Json ) -> Envelope {
		let account = place.map( |place| ( "account" , place.account.into() ) );
		let parts = [ ( "verb" , verb.into() ) , ( "input" , input ) , ( "action_id" , self.action.into() ) ];
		let sent = Sent {
			body: Json::object( parts.into_iter().chain( account ) ).to_string().into_bytes() ,
			beside: Some( Vec::new() ) ,
			came: Came::Claude( place.map( |place| place.app ) ) ,
			handshake: None ,
			site: self.site.clone() ,
			bearer: Some( self.key.clone() ) ,
			cookie: String::new() ,
			// It was looked at before.
			origin: None ,
			idempotency_key: None ,
			browser: self.browser.clone() ,
			visitor: self.visitor.clone() ,
			take_try: None ,
			part: Some( self.part.clone() ) ,
			seat: Seat::in_all( &self.turns ).await ,
			can_follow: true ,
		};
		let dispatcher = Arc::clone( &self.dispatcher );
		let answered = spawn_blocking( move || dispatcher.answer( sent ) ).await;
		let mut envelope = answered.unwrap_or_else( |error| {
			log!( "[error] a tool ended without an answer: {error}" );
			Envelope::failed( Uuid::random() , Failure::host_failed() )
		});
		self.keep( envelope.held.take() );
		envelope
	}

	/// Counts memory until the answer has gone.
	pub fn keep( &self , held: Option<Held> ) {
		self.held.lock().unwrap_or_else( PoisonError::into_inner ).extend( held );
	}

	/// Waits until a job ends, but not for ever, and says whether it did.
	pub async fn wait_for( &self , place: Place , job: &str ) -> Result<bool , Failure> {
		let input = Json::object( [ ( "id" , job.into() ) ] );
		let envelope = self.send( Some( place ) , "lambdas.follow" , input ).await;
		envelope.outcome?;
		let Some( Beside::Follow( mut follows ) ) = envelope.beside else { return Ok( false ) };
		let started = Instant::now();
		while let Some( left ) = LONGEST_WAIT.checked_sub( started.elapsed() ) {
			if follows.take().await.1 {
				return Ok( true );
			}
			if Follows::is_cut( &follows ) || timeout( left , follows.wait() ).await.is_err() {
				break;
			}
		}
		Ok( false )
	}
}
