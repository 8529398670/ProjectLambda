//! Sends what waits, and tries again for a day.

use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Weak };
use std::thread;
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::{ SignedDuration , Timestamp };

use super::{ Answer , Waiting , Webhook , Webhooks , place_of };
use crate::encryption::{ Uuid , hmac_sha256 };
use crate::log;
use crate::people::Instance;
use crate::store::CALLBACKS;

const EVERY: Duration = Duration::from_secs( 1 );

/// How many go out at once.
const AT_ONCE: usize = 8;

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
				if is_open() {
					webhooks.round( Timestamp::now() );
				}
			}
		})?;
		Ok( going )
	}

	/// Sends all that is due.
	pub( crate ) fn round( &self , now: Timestamp ) {
		for instance in self.people.instances() {
			if instance.is_test || instance.removed().is_some() {
				continue;
			}
			if let Err( error ) = self.send_due( &instance , now ) {
				log!( "[error] the webhooks of {}: {error:#}" , instance.short_name() );
			}
		}
	}

	fn send_due( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		let due = instance.database.view( |tx| {
			let mut due = Vec::new();
			for ( place , one ) in tx.list::<Waiting>( CALLBACKS , &[] , None , AT_ONCE )? {
				let at = u64::from_be_bytes( *place.first_chunk().context( "a time" )? );
				if Timestamp::from_millisecond( i64::try_from( at )? )? <= now {
					due.push( ( place , one ) );
				}
			}
			Ok( due )
		})?;
		if due.is_empty() {
			return Ok( () );
		}
		let all = instance.webhooks();
		let done: Vec<_> = thread::scope( |scope| {
			let each = due.into_iter().map( |( place , one )| {
				let webhook = all.get( &one.name );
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
		for ( place , id , one , answer ) in done {
			let wrong = answer.wrong();
			let is_over = now.duration_since( one.made ) >= TRIED_FOR;
			let again = matches!( answer , Answer::Failed( _ ) ) && !is_over;
			if let Some( wrong ) = &wrong {
				let more = if again { "It is tried again" } else { "It is not tried again" };
				log!( "[webhook] {} did not take a message: {wrong}. {more}" , one.name );
			}
			self.note( instance.id , &one.name , wrong );
			instance.database.update( |tx| {
				tx.delete( CALLBACKS , &place )?;
				if again {
					let next = Waiting { tries: one.tries + 1 , ..one.clone() };
					tx.put( CALLBACKS , &place_of( now + wait_after( one.tries ) , id ) , &next )?;
				}
				Ok( () )
			})?;
		}
		Ok( () )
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

fn wait_after( tries: u32 ) -> SignedDuration {
	let times = 1i32.checked_shl( tries.min( 20 ) ).unwrap_or( i32::MAX );
	FIRST_WAIT.checked_mul( times ).unwrap_or( LONGEST_WAIT ).min( LONGEST_WAIT )
}
