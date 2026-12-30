//! Sends what waits, and tries again for a day.

use std::collections::{ BTreeSet , HashMap , HashSet };
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::{ SignedDuration , Timestamp };

use super::{ Answer , Later , Waiting , Webhook , Webhooks , place_of };
use crate::encryption::{ Uuid , hmac_sha256 };
use crate::keeping::steady_now;
use crate::log;
use crate::log::caught;
use crate::people::Instance;
use crate::store::CALLBACKS;

const EVERY: Duration = Duration::from_secs( 1 );

/// How many webhooks get something at once, and how many messages one of them gets.
const AT_ONCE: usize = 8;

/// How much of them is in memory at once for one webhook, in bytes, apart from the last one.
const MOST_AT_ONCE: usize = 8 * 1000 * 1000;

/// The first wait. Each after it is twice as long, up to an hour.
const FIRST_WAIT: SignedDuration = SignedDuration::from_secs( 10 );
const LONGEST_WAIT: SignedDuration = SignedDuration::from_mins( 60 );

/// How long it is tried.
const TRIED_FOR: SignedDuration = SignedDuration::from_hours( 24 );

impl Webhooks {
	/// Sends what there is from now on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start(
		self: &Arc<Self> ,
		is_open: impl Fn() -> bool + Send + 'static ,
	) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		let weak: Weak<Self> = Arc::downgrade( self );
		thread::Builder::new().name( "webhooks".to_owned() ).spawn( move || {
			while gone.recv_timeout( EVERY ) == Err( RecvTimeoutError::Timeout ) {
				let Some( webhooks ) = weak.upgrade() else { return };
				// One that is tried for too long is given up, and a wrong clock must not do that.
				if is_open()
					&& let Some( now ) = steady_now()
				{
					let done = caught( || {
						webhooks.begin_due( now );
						Ok( () )
					});
					if let Err( error ) = done {
						log!( "[error] webhooks: {error:#}" );
					}
				}
			}
		})?;
		Ok( going )
	}

	/// Begins to send what is due, and waits for none of it.
	fn begin_due( self: &Arc<Self> , now: Timestamp ) {
		let mut due = self.due( now );
		// It goes on after the one that began last, so slow ones cannot keep the others waiting.
		due.sort_by( |one , other| ( one.0.id , &one.1 ).cmp( &( other.0.id , &other.1 ) ) );
		if let Some( ( id , name ) ) = &*lock( &self.served ) {
			let first = due.partition_point( |one| ( one.0.id , &one.1 ) <= ( *id , name ) );
			due.rotate_left( first );
		}
		for ( instance , name ) in due {
			let place = ( instance.id , name.clone() );
			{
				let mut busy = lock( &self.busy );
				if busy.len() >= AT_ONCE {
					return;
				}
				if !busy.insert( place.clone() ) {
					continue;
				}
			}
			*lock( &self.served ) = Some( place.clone() );
			let going = Going { all: Arc::clone( self ) , place };
			let begun = thread::Builder::new().name( "webhook".to_owned() ).spawn( move || {
				going.all.send_due( &instance , &name , now );
			});
			if let Err( error ) = begun {
				log!( "[error] a webhook cannot be sent: {error}" );
			}
		}
	}

	/// Sends all that is due, and waits until that is done.
	#[ cfg( test ) ]
	pub( crate ) fn round( &self , now: Timestamp ) {
		thread::scope( |scope| {
			for ( instance , name ) in self.due( now ) {
				scope.spawn( move || self.send_due( &instance , &name , now ) );
			}
		});
	}

	/// The webhooks that something is due for, apart from those that rest.
	fn due( &self , now: Timestamp ) -> Vec<( Arc<Instance> , String )> {
		let mut found = Vec::new();
		for instance in self.people.instances() {
			if instance.is_test || instance.removed().is_some() {
				continue;
			}
			self.save_again( &instance );
			match self.waiting( &instance , now ) {
				Ok( all ) => {
					let names: BTreeSet<_> = all.into_iter().map( |( _ , name )| name ).collect();
					let names =
						names.into_iter().filter( |name| !self.rests( instance.id , name , now ) );
					found.extend( names.map( |name| ( Arc::clone( &instance ) , name ) ) );
				}
				Err( error ) => {
					log!( "[error] the webhooks of {}: {error:#}" , instance.short_name() );
				}
			}
		}
		found
	}

	/// The places of what is due, the oldest first, and for which webhook each is. Each message is
	/// read once for that, and they can be large, so only one of them is in memory at a time.
	fn waiting( &self , instance: &Instance , now: Timestamp ) -> Result<Vec<( Vec<u8> , String )>> {
		// They were sent, and only the disk does not know it.
		let sent: HashSet<_> = lock( &self.unsaved )
			.get( &instance.id )
			.into_iter()
			.flat_map( HashMap::keys )
			.cloned()
			.collect();
		let mut all = lock( &self.names );
		let names = all.entry( instance.id ).or_default();
		instance.database.view( |tx| {
			let places = tx.places( CALLBACKS , &[] , None , usize::MAX )?;
			let there: HashSet<_> = places.iter().collect();
			names.retain( |place , _| there.contains( place ) );
			let mut due = Vec::new();
			for place in &places {
				if sent.contains( place ) || !is_due( place , now )? {
					continue;
				}
				if !names.contains_key( place ) {
					#[ cfg( test ) ]
					self.reads.fetch_add( 1 , std::sync::atomic::Ordering::Relaxed );
					let Some( one ) = tx.get::<Waiting>( CALLBACKS , place )? else { continue };
					names.insert( place.clone() , one.name );
				}
				due.push( ( place.clone() , names[ place ].clone() ) );
			}
			Ok( due )
		})
	}

	fn rests( &self , instance: Uuid , name: &str , now: Timestamp ) -> bool {
		let resting = lock( &self.resting );
		// A clock that was ahead must not keep it resting.
		resting.get( &( instance , name.to_owned() ) ).is_some_and( |( until , _ )| {
			*until > now && until.duration_since( now ) <= LONGEST_WAIT * 2
		})
	}

	/// Sends what is due for one webhook.
	fn send_due( &self , instance: &Instance , name: &str , now: Timestamp ) {
		if let Err( error ) = self.try_due( instance , name , now ) {
			log!( "[error] the webhook {name} of {}: {error:#}" , instance.short_name() );
		}
	}

	fn try_due( &self , instance: &Instance , name: &str , now: Timestamp ) -> Result<()> {
		let due = self.waiting( instance , now )?.into_iter().filter( |( _ , one )| one == name );
		let mut due = due.map( |( place , _ )| place );
		let read = |place: Vec<u8>| {
			#[ cfg( test ) ]
			self.reads.fetch_add( 1 , std::sync::atomic::Ordering::Relaxed );
			let one = instance.database.view( |tx| tx.get::<Waiting>( CALLBACKS , &place ) )?;
			anyhow::Ok( one.map( |one| ( place , one ) ) )
		};
		let place = ( instance.id , name.to_owned() );
		let began = Instant::now();
		let mut is_there = true;
		// The oldest goes first and alone. If nobody answers, the others would wait there as long. If
		// only that message is refused, the next one goes in its place.
		for one in due.by_ref().take( AT_ONCE ) {
			let Some( one ) = read( one )? else { continue };
			match self.send_all( instance , name , vec![ one ] , now )? {
				Went::Well => {
					lock( &self.resting ).remove( &place );
					let ( mut rest , mut size ) = ( Vec::new() , 0 );
					while rest.len() < AT_ONCE - 1 && size < MOST_AT_ONCE {
						let Some( one ) = due.next() else { break };
						if let Some( one ) = read( one )? {
							size += one.1.body.len();
							rest.push( one );
						}
					}
					self.send_all( instance , name , rest , now )?;
					return Ok( () );
				}
				Went::Refused => {}
				Went::Nowhere => {
					is_there = false;
					break;
				}
			}
		}
		if is_there {
			lock( &self.resting ).remove( &place );
			return Ok( () );
		}
		let mut resting = lock( &self.resting );
		let times = resting.get( &place ).map_or( 0 , |( _ , times )| *times );
		// The try itself can have taken longer than the first wait.
		let until = now + wait_after( times ) + began.elapsed();
		resting.insert( place , ( until , times.saturating_add( 1 ) ) );
		Ok( () )
	}

	/// Sends messages of one webhook at once, and says how the worst of them went.
	fn send_all(
		&self ,
		instance: &Instance ,
		name: &str ,
		due: Vec<( Vec<u8> , Waiting )> ,
		now: Timestamp ,
	) -> Result<Went> {
		let all = instance.webhooks();
		let webhook = all.get( name );
		let done: Vec<_> = thread::scope( |scope| {
			let each = due.into_iter().map( |( place , one )| {
				scope.spawn( move || {
					let id = Uuid::from_slice( &place[ 8.. ] ).unwrap_or( Uuid( [ 0; 16 ] ) );
					// One that was removed has nothing to send any more.
					let answer = webhook.map_or( Answer::Gone , |webhook| {
						self.send_one( webhook , id , &one.body , now )
					});
					( place , id , one , answer )
				})
			});
			let each: Vec<_> = each.collect();
			each.into_iter().filter_map( |one| one.join().ok() ).collect()
		});
		let mut went = Went::Well;
		for ( place , id , one , answer ) in done {
			let wrong = answer.wrong();
			let is_over = now.duration_since( one.made ) >= TRIED_FOR;
			let own = match answer {
				Answer::Taken | Answer::Gone => Went::Well ,
				Answer::Refused( _ ) => Went::Refused ,
				Answer::Failed( _ ) => Went::Nowhere ,
			};
			went = went.max( own );
			let again = own != Went::Well && !is_over;
			if let Some( wrong ) = &wrong {
				let more = if again { "It is tried again" } else { "It is not tried again" };
				log!( "[webhook] {} did not take a message: {wrong}. {more}" , one.name );
			}
			self.note( instance.id , &one.name , wrong );
			let next = again.then( || ( place_of( now + wait_after( one.tries ) , id ) , one.tries + 1 ) );
			if let Err( error ) = self.move_on( instance , &[ ( &place , next.as_ref() ) ] ) {
				log!( "[error] how a message to {} went is not saved yet: {error:#}" , one.name );
				lock( &self.unsaved ).entry( instance.id ).or_default().insert( place , next );
			}
		}
		Ok( went )
	}

	/// Takes messages away that were sent, or puts them where they are tried again.
	fn move_on( &self , instance: &Instance , all: &[ ( &Vec<u8> , Option<&Later> ) ] ) -> Result<()> {
		#[ cfg( test ) ]
		anyhow::ensure!( !self.is_disk_full.load( std::sync::atomic::Ordering::Relaxed ) , "no room" );
		instance.database.update( |tx| {
			for ( place , next ) in all {
				let Some( one ) = tx.get::<Waiting>( CALLBACKS , place )? else { continue };
				tx.delete( CALLBACKS , place )?;
				if let Some( ( to , tries ) ) = next {
					tx.put( CALLBACKS , to , &Waiting { tries: *tries , ..one } )?;
				}
			}
			Ok( () )
		})
	}

	/// Does that once more for those where it could not be saved.
	fn save_again( &self , instance: &Instance ) {
		// Nothing is locked meanwhile, because another write can take long.
		let Some( all ) = lock( &self.unsaved ).get( &instance.id ).cloned() else { return };
		let those: Vec<_> = all.iter().map( |( place , next )| ( place , next.as_ref() ) ).collect();
		if self.move_on( instance , &those ).is_err() {
			return;
		}
		let mut unsaved = lock( &self.unsaved );
		if let Some( left ) = unsaved.get_mut( &instance.id ) {
			left.retain( |place , _| !all.contains_key( place ) );
			if left.is_empty() {
				unsaved.remove( &instance.id );
			}
		}
	}

	/// Signs a message and sends it. The ID stays the same each time, so whoever gets it twice can
	/// tell.
	pub( super ) fn send_one(
		&self ,
		webhook: &Webhook ,
		id: Uuid ,
		body: &str ,
		now: Timestamp ,
	) -> Answer {
		let Some( key ) = webhook.key() else {
			return Answer::Failed( "its secret cannot be read".to_owned() );
		};
		let ( id , at ) = ( format!( "msg_{id}" ) , now.as_second() );
		let signature = hmac_sha256( &key , format!( "{id}.{at}.{body}" ).as_bytes() );
		let headers = [
			"Content-Type: application/json".to_owned() ,
			format!( "webhook-id: {id}" ) ,
			format!( "webhook-timestamp: {at}" ) ,
			format!( "webhook-signature: v1,{}" , STANDARD.encode( signature ) ) ,
			"Expect:".to_owned() ,
		];
		self.send.send( &webhook.address , &self.private , &headers , body )
	}
}

/// How messages went, the best first.
#[ derive( Clone , Copy , PartialEq , Eq , PartialOrd , Ord ) ]
enum Went {
	Well ,
	Refused ,
	Nowhere ,
}

/// One that something is on its way to, until that is done.
struct Going {
	all: Arc<Webhooks> ,
	place: ( Uuid , String ) ,
}

impl Drop for Going {
	fn drop( &mut self ) {
		lock( &self.all.busy ).remove( &self.place );
	}
}

fn lock<T>( one: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// A panic cannot leave them half changed.
	one.lock().unwrap_or_else( PoisonError::into_inner )
}

/// Whether the message at a place is due.
fn is_due( place: &[ u8 ] , now: Timestamp ) -> Result<bool> {
	let at = u64::from_be_bytes( *place.first_chunk().context( "a time" )? );
	let at = Timestamp::from_millisecond( i64::try_from( at )? )?;
	// One that is further away than any wait is from a clock that was ahead.
	Ok( at <= now || at.duration_since( now ) > LONGEST_WAIT * 2 )
}

fn wait_after( tries: u32 ) -> SignedDuration {
	let times = 1i32.checked_shl( tries.min( 20 ) ).unwrap_or( i32::MAX );
	FIRST_WAIT.checked_mul( times ).unwrap_or( LONGEST_WAIT ).min( LONGEST_WAIT )
}
