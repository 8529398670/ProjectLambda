//! The one shape of everything that proves who someone is: links, sessions and
//! keys.

use std::collections::HashMap;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::{ fmt , iter };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };

use crate::encryption::{ ApiSecret , KEY_SIZE , SecretHash , Uuid , random };
use crate::wire::{ Reach , Run };

/// The scope of a link or a session. A key has the UUID of its instance there.
pub const HOST_SCOPE: &str = "host";

/// How long a page key works. The shell gets a new one before that.
pub( crate ) const PAGE_KEY_LASTS: SignedDuration = SignedDuration::from_mins( 10 );

/// Written as `<scope>.<id>.<secret>`. The ID finds the record, and the record has
/// only a hash of the secret.
#[ derive( Clone ) ]
pub struct Credential {
	pub scope: String ,
	pub id: Uuid ,
	secret: [ u8; KEY_SIZE ] ,
}

/// Keeps the secret out of every log.
impl fmt::Debug for Credential {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[credential]" )
	}
}

impl Credential {
	/// Makes one that nobody has yet.
	#[ must_use ]
	pub fn new( scope: &str ) -> Self {
		Self { scope: scope.to_owned() , id: Uuid::random() , secret: random() }
	}

	/// Makes one with an ID that whoever asked for it has chosen.
	#[ must_use ]
	pub fn with_id( scope: &str , id: Uuid ) -> Self {
		Self { id , ..Self::new( scope ) }
	}

	/// The credential itself, for whoever it is given to.
	#[ must_use ]
	pub fn reveal( &self ) -> String {
		format!( "{}.{}.{}" , self.scope , self.id , URL_SAFE_NO_PAD.encode( self.secret ) )
	}

	/// All of it but the secret.
	#[ must_use ]
	pub fn start( &self ) -> String {
		format!( "{}.{}" , self.scope , self.id )
	}

	/// What the host keeps of it.
	#[ must_use ]
	pub fn hash( &self ) -> SecretHash {
		SecretHash::of( &self.secret )
	}

	#[ must_use ]
	pub fn matches( &self , hash: &SecretHash ) -> bool {
		hash.matches( &self.secret )
	}

	/// What end-to-end docs open with, if it is an API key.
	#[ must_use ]
	pub fn api_secret( &self ) -> ApiSecret {
		ApiSecret::new( self.secret )
	}

	/// Reads a credential, which is written in one way only.
	#[ must_use ]
	pub fn parse( text: &str ) -> Option<Self> {
		let mut parts = text.split( '.' );
		let ( scope , id , secret ) = ( parts.next()? , parts.next()? , parts.next()? );
		if parts.next().is_some() {
			return None;
		}
		let secret = URL_SAFE_NO_PAD.decode( secret ).ok()?.try_into().ok()?;
		Some( Self { scope: scope.to_owned() , id: id.parse().ok()? , secret } )
	}

	/// Reads one of the host itself: a link or a session.
	#[ must_use ]
	pub fn parse_host( text: &str ) -> Option<Self> {
		Self::parse( text ).filter( |credential| credential.scope == HOST_SCOPE )
	}
}

/// The keys of the pages that are open. They are only in memory, so a restart ends
/// all of them.
#[ derive( Debug , Default ) ]
pub struct PageKeys( Mutex<HashMap<Uuid , PageKey>> );

/// The keys of the lambdas that run.
#[ derive( Debug , Default ) ]
pub struct CallKeys( Mutex<HashMap<Uuid , KeyOfCall>> );

/// What the host keeps of one of them.
#[ derive( Debug ) ]
struct KeyOfCall {
	hash: SecretHash ,
	/// The sandbox of the call.
	sandbox: Uuid ,
	reach: Arc<Reach> ,
}

/// Whether a call is over. Every copy knows it as soon as one does.
#[ derive( Clone , Debug , Default ) ]
pub struct Ending {
	own: Arc<Mutex<bool>> ,
	/// Of the page that called it. It is over with that one too.
	above: Vec<Arc<Mutex<bool>>> ,
	/// The end of the API key that it is for, if that has one.
	until: Option<Timestamp> ,
}

/// It says nothing about what a key reaches.
impl PartialEq for Ending {
	fn eq( &self , _: &Self ) -> bool {
		true
	}
}

impl Eq for Ending {}

impl Ending {
	/// Makes the one of a call that this one makes.
	#[ must_use ]
	pub fn below( &self ) -> Self {
		let above = self.all().map( Arc::clone ).collect();
		Self { own: Arc::default() , above , until: self.until }
	}

	/// The same, which is also over at a time.
	#[ must_use ]
	pub fn until( self , until: Option<Timestamp> ) -> Self {
		Self { until , ..self }
	}

	/// Keeps the call from ending as long as what this gives is held. There is nothing if it
	/// has ended.
	#[ must_use ]
	pub fn hold( &self ) -> Option<Vec<MutexGuard<'_ , bool>>> {
		if self.is_past() {
			return None;
		}
		self.all().map( |one| Some( lock( one ) ).filter( |ended| !**ended ) ).collect()
	}

	#[ must_use ]
	pub fn is_over( &self ) -> bool {
		self.is_past() || self.all().any( |one| *lock( one ) )
	}

	fn is_past( &self ) -> bool {
		self.until.is_some_and( |until| until <= Timestamp::now() )
	}

	/// Whether both are of the same call.
	#[ must_use ]
	pub fn is_same( &self , other: &Self ) -> bool {
		Arc::ptr_eq( &self.own , &other.own )
	}

	/// Whether anything besides the one who asks still goes by it.
	fn is_used( &self ) -> bool {
		Arc::strong_count( &self.own ) > 1
	}

	pub( crate ) fn end( &self ) {
		*lock( &self.own ) = true;
	}

	fn all( &self ) -> impl Iterator<Item = &Arc<Mutex<bool>>> {
		iter::once( &self.own ).chain( &self.above )
	}
}

fn lock( ended: &Mutex<bool> ) -> MutexGuard<'_ , bool> {
	ended.lock().unwrap_or_else( PoisonError::into_inner )
}

/// The key of one call. It works until this is dropped.
#[ derive( Debug ) ]
pub struct CallKey {
	credential: Credential ,
	ending: Ending ,
	keys: Arc<CallKeys> ,
}

impl CallKeys {
	/// Makes the key of a call in this sandbox.
	#[ must_use ]
	pub fn add( self: &Arc<Self> , sandbox: Uuid , reach: Reach ) -> CallKey {
		let credential = Credential::new( &reach.instance.to_string() );
		let ending = reach.ending.clone();
		let key = KeyOfCall { hash: credential.hash() , sandbox , reach: Arc::new( reach ) };
		self.lock().insert( credential.id , key );
		CallKey { credential , ending , keys: Arc::clone( self ) }
	}

	/// Finds what a key reaches, if its call has not ended. In any sandbox but its own, where
	/// that is known, it is worth nothing.
	#[ must_use ]
	pub fn find( &self , text: &str , from: Option<Uuid> ) -> Option<Arc<Reach>> {
		let credential = Credential::parse( text )?;
		let keys = self.lock();
		let key = keys.get( &credential.id )?;
		let good = credential.matches( &key.hash )
			&& credential.scope == key.reach.instance.to_string()
			&& from.is_none_or( |from| from == key.sandbox );
		// That of an always-on lambda ends by its time, unless it is renewed.
		let run = key.reach.run.as_ref().filter( |run| run.always.is_some() );
		let good = good && run.is_none_or( |run| Timestamp::now() < run.ends );
		good.then( || Arc::clone( &key.reach ) )
	}

	/// Lets the key of an always-on lambda work until then, if it is still there.
	pub fn renew( &self , id: Uuid , ends: Timestamp ) {
		if let Some( key ) = self.lock().get_mut( &id )
			&& let Some( run ) = &key.reach.run
		{
			let run = Run { ends , ..run.clone() };
			key.reach = Arc::new( Reach { run: Some( run ) , ..Reach::clone( &key.reach ) } );
		}
	}

	/// Ends the calls that are meant. What they are saving is saved first.
	pub fn end( &self , is_meant: impl Fn( &Reach ) -> bool ) {
		let ending: Vec<_> = {
			let keys = self.lock();
			let meant = keys.values().filter( |key| is_meant( &key.reach ) );
			meant.map( |key| key.reach.ending.clone() ).collect()
		};
		ending.iter().for_each( Ending::end );
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , KeyOfCall>> {
		// A panic cannot leave the list half changed.
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

impl CallKey {
	#[ must_use ]
	pub fn id( &self ) -> Uuid {
		self.credential.id
	}

	/// The key itself, for the lambda.
	#[ must_use ]
	pub fn reveal( &self ) -> String {
		self.credential.reveal()
	}
}

impl Drop for CallKey {
	fn drop( &mut self ) {
		self.keys.lock().remove( &self.credential.id );
		// A write that began before is saved first, and none is after this.
		self.ending.end();
	}
}

/// What the host keeps of one page key.
#[ derive( Clone , Debug ) ]
pub struct PageKey {
	hash: SecretHash ,
	/// The key ends with it, which is for the caller to check.
	pub session: Uuid ,
	/// Fixed when the key was made.
	pub reach: Arc<Reach> ,
	ends: Timestamp ,
}

impl PageKeys {
	/// Makes a key and says when it ends.
	pub fn add( &self , session: Uuid , reach: Reach , now: Timestamp ) -> ( String , Timestamp ) {
		let credential = Credential::new( &reach.instance.to_string() );
		let ends = now + PAGE_KEY_LASTS;
		let key = PageKey { hash: credential.hash() , session , reach: Arc::new( reach ) , ends };
		// A panic cannot leave the list half changed.
		let mut keys = self.0.lock().unwrap_or_else( PoisonError::into_inner );
		// What was asked with it can still go on, such as a stream, and has to end with the
		// session.
		keys.retain( |_ , key| {
			let is_used = Arc::strong_count( &key.reach ) > 1 || key.reach.ending.is_used();
			now < key.ends + PAGE_KEY_LASTS || is_used
		});
		keys.insert( credential.id , key );
		( credential.reveal() , ends )
	}

	/// Ends all keys but some, by their session and what they reach, also for what was asked with them and still
	/// waits. What is being saved is saved first.
	pub fn keep( &self , is_there: impl Fn( Uuid , &Reach ) -> bool ) {
		let mut gone = Vec::new();
		{
			let mut keys = self.0.lock().unwrap_or_else( PoisonError::into_inner );
			keys.retain( |_ , key| {
				let stays = is_there( key.session , &key.reach );
				if !stays {
					gone.push( key.reach.ending.clone() );
				}
				stays
			});
		}
		gone.iter().for_each( Ending::end );
	}

	/// Finds a key that has not run out.
	#[ must_use ]
	pub fn find( &self , text: &str , now: Timestamp ) -> Option<PageKey> {
		let credential = Credential::parse( text )?;
		let keys = self.0.lock().unwrap_or_else( PoisonError::into_inner );
		let key = keys.get( &credential.id )?;
		let good = credential.matches( &key.hash )
			&& credential.scope == key.reach.instance.to_string()
			&& now < key.ends;
		good.then( || key.clone() )
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	fn reach_to( instance: Uuid , account: Uuid ) -> Reach {
		Reach::nothing( instance , account )
	}

	#[ test ]
	fn a_call_ends_with_its_page() {
		let page = Ending::default();
		let [ first , second ] = [ page.below() , page.below() ];
		first.end();
		assert!( first.hold().is_none() );
		assert!( page.hold().is_some() && second.hold().is_some() );
		page.end();
		assert!( second.hold().is_none() );
	}

	#[ test ]
	fn a_call_ends_at_the_time_of_its_key() {
		let key = Ending::default();
		let ends = |seconds| Some( Timestamp::now() + SignedDuration::from_secs( seconds ) );
		let good = key.below().until( ends( 60 ) );
		assert!( good.hold().is_some() && !good.below().is_over() );
		let past = key.below().until( ends( -1 ) );
		assert!( past.hold().is_none() && past.below().is_over() );
		key.end();
		assert!( good.is_over() );
	}

	#[ test ]
	fn what_goes_on_for_long_ends_with_its_session() {
		let ( keys , now ) = ( PageKeys::default() , Timestamp::now() );
		let [ instance , account , session ] = [ Uuid::random() , Uuid::random() , Uuid::random() ];
		let ( text , _ ) = keys.add( session , reach_to( instance , account ) , now );
		let stream = keys.find( &text , now ).unwrap().reach.ending.clone();
		let later = now + PAGE_KEY_LASTS * 5;
		keys.add( session , reach_to( instance , account ) , later );
		assert_eq!( keys.0.lock().unwrap().len() , 2 );
		keys.keep( |_ , _| false );
		assert!( stream.is_over() );
		// What nobody uses any more is forgotten.
		keys.add( session , reach_to( instance , account ) , now );
		keys.add( session , reach_to( instance , account ) , later );
		assert_eq!( keys.0.lock().unwrap().len() , 1 );
	}

	#[ test ]
	fn call_keys() {
		let keys = Arc::new( CallKeys::default() );
		let [ instance , one , two ] = [ Uuid::random() , Uuid::random() , Uuid::random() ];
		let ( first , second ) =
			( keys.add( one , reach_to( instance , one ) ) , keys.add( two , reach_to( instance , two ) ) );
		let ( text , other ) = ( first.reveal() , second.reveal() );
		let account = |key: &str| keys.find( key , None ).map( |reach| reach.account );
		assert_eq!( ( account( &text ) , account( &other ) ) , ( Some( one ) , Some( two ) ) );
		assert!( keys.find( &text , Some( one ) ).is_some() && keys.find( &text , Some( two ) ).is_none() );

		let [ scope , id , secret ] = text.split( '.' ).collect::<Vec<_>>().try_into().unwrap();
		let other_secret = other.rsplit( '.' ).next().unwrap();
		for bad in [
			String::new() ,
			format!( "host.{id}.{secret}" ) ,
			format!( "{}.{id}.{secret}" , Uuid::random() ) ,
			format!( "{scope}.{id}.{other_secret}" ) ,
			format!( "{scope}.{}.{secret}" , Uuid::random() ) ,
		] {
			assert_eq!( account( &bad ) , None , "{bad}" );
		}
		let ending = keys.find( &text , None ).unwrap().ending.clone();
		assert!( ending.hold().is_some() );
		drop( first );
		assert!( ending.hold().is_none() );
		assert_eq!( ( account( &text ) , account( &other ) ) , ( None , Some( two ) ) );
		assert!( !format!( "{second:?}" ).contains( other_secret ) );
	}

	#[ test ]
	fn page_keys() {
		let keys = PageKeys::default();
		let start: Timestamp = "2026-12-22T12:00:00Z".parse().unwrap();
		let [ instance , session ] = [ Uuid::random() , Uuid::random() ];
		let reach = |account| reach_to( instance , account );
		let ( one , two ) = ( Uuid::random() , Uuid::random() );
		let ( key , ends ) = keys.add( session , reach( one ) , start );
		let ( other , _ ) = keys.add( session , reach( two ) , start );
		assert_eq!( ends.to_string() , "2026-12-22T12:10:00Z" );
		let account = |key: &str , now| keys.find( key , now ).map( |found| found.reach.account );
		let last = ends - SignedDuration::from_secs( 1 );
		assert_eq!( ( account( &key , start ) , account( &key , last ) ) , ( Some( one ) , Some( one ) ) );
		assert_eq!( account( &other , start ) , Some( two ) );
		assert_eq!( account( &key , ends ) , None );
		assert_eq!( keys.find( &key , start ).unwrap().session , session );

		let [ scope , id , secret ] = key.split( '.' ).collect::<Vec<_>>().try_into().unwrap();
		let [ _ , other_id , other_secret ] =
			other.split( '.' ).collect::<Vec<_>>().try_into().unwrap();
		for bad in [
			String::new() ,
			format!( "host.{id}.{secret}" ) ,
			format!( "{}.{id}.{secret}" , Uuid::random() ) ,
			format!( "{scope}.{other_id}.{secret}" ) ,
			format!( "{scope}.{id}.{other_secret}" ) ,
			format!( "{scope}.{}.{secret}" , Uuid::random() ) ,
			format!( "{scope}.{id}.{secret}." ) ,
		] {
			assert_eq!( account( &bad , start ) , None , "{bad}" );
		}
		// Those that ran out do not pile up.
		let ( last , _ ) = keys.add( session , reach( one ) , ends + PAGE_KEY_LASTS );
		assert_eq!( keys.0.lock().unwrap().len() , 1 );

		// What was asked with a key ends with its session, also if the key ran out since.
		let later = ends + PAGE_KEY_LASTS;
		let found = keys.find( &last , later ).unwrap().reach;
		let ( stays , _ ) = keys.add( Uuid::random() , reach( two ) , later + PAGE_KEY_LASTS );
		keys.keep( |one , _| one != session );
		assert!( found.ending.hold().is_none() );
		let stays = keys.find( &stays , later + PAGE_KEY_LASTS ).unwrap();
		assert!( stays.reach.ending.hold().is_some() );
		assert_eq!( keys.0.lock().unwrap().len() , 1 );
	}

	#[ test ]
	fn credentials() {
		let made = Credential::new( HOST_SCOPE );
		let text = made.reveal();
		let read = Credential::parse_host( &text ).unwrap();
		assert!( read.matches( &made.hash() ) && read.id == made.id && read.reveal() == text );
		assert!( !Credential::new( HOST_SCOPE ).matches( &made.hash() ) );
		assert_eq!( format!( "{made:?}" ) , "[credential]" );

		let ( start , secret ) = text.rsplit_once( '.' ).unwrap();
		// The last character of 43 has two bits that mean nothing.
		let twin = |last: char| format!( "{start}.{}{last}" , &secret[ ..42 ] );
		let same = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
			.chars()
			.filter( |last| Credential::parse( &twin( *last ) ).is_some() );
		assert_eq!( same.count() , 16 );
		for bad in [
			"" ,
			"host" ,
			&format!( "{text}." ) ,
			&format!( "{text}\n" ) ,
			&format!( "{text}=" ) ,
			&text[ ..text.len() - 1 ] ,
			&text.replacen( '-' , "" , 1 ) ,
		] {
			assert!( Credential::parse( bad ).is_none() , "took {bad:?}" );
		}
		assert!( Credential::parse_host( &text.replacen( "host" , "other" , 1 ) ).is_none() );
	}
}
