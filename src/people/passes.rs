//! How a browser that is signed in at the host's own address gets in at that of an app,
//! without asking the person again. A pass is good for a minute, once, at one address
//! and for one key, so nobody gains anything by seeing one.

use std::collections::HashMap;
use std::sync::{ Mutex , MutexGuard , PoisonError };

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };

use super::People;
use super::device::Device;
use super::links::bad_link;
use super::sessions::{ Entry , Session , Way , end_session };
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::store::SESSIONS;
use crate::wire::{ Call , Failure , Input , SignedIn , Site };

const LASTS: SignedDuration = SignedDuration::from_secs( 60 );

/// The passes that nobody has used yet. A restart ends them, and then the browser asks
/// for another one.
#[ derive( Default ) ]
pub( super ) struct Passes( Mutex<HashMap<Uuid , Pass>> );

struct Pass {
	hash: SecretHash ,
	ends: Timestamp ,
	site: Site ,
	/// The public key that the browser made at the app's address, in base64url.
	sign: String ,
	/// Whose browser asked for it.
	from: SignedIn ,
}

impl Passes {
	fn all( &self ) -> MutexGuard<'_ , HashMap<Uuid , Pass>> {
		// Each change is one step, so a panic leaves nothing half done.
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Ends those for some addresses.
	pub fn end( &self , is_meant: impl Fn( &Site ) -> bool ) {
		self.all().retain( |_ , pass| !is_meant( &pass.site ) );
	}
}

impl People {
	/// Makes a pass for one app's own address and one key of a browser there. Whether the
	/// person may open the app is checked before.
	#[ must_use ]
	pub fn new_pass( &self , from: SignedIn , site: Site , sign: &str ) -> String {
		let credential = Credential::new( HOST_SCOPE );
		let now = ( self.now )();
		let pass = Pass {
			hash: credential.hash() ,
			ends: now + LASTS ,
			site ,
			sign: sign.to_owned() ,
			from ,
		};
		let mut all = self.passes.all();
		all.retain( |_ , pass| now < pass.ends );
		all.insert( credential.id , pass );
		credential.reveal()
	}

	/// Signs in with a pass. Whatever is not right about it, the answer is that of a bad
	/// link, and the pass is used up all the same.
	pub( super ) fn use_pass( &self , input: &Input , call: &mut Call ) -> Result<Json> {
		let credential = Credential::parse_host( input.text( "pass" )? ).ok_or_else( bad_link )?;
		let missing = || Failure::bad_input( "device" , "device is missing." );
		let device = Device::read( input )?.ok_or_else( missing )?;
		let pass = {
			let mut all = self.passes.all();
			let is_it = |pass: &Pass| credential.matches( &pass.hash );
			if all.get( &credential.id ).is_some_and( is_it ) {
				all.remove( &credential.id )
			} else {
				None
			}
		};
		let now = ( self.now )();
		let is_good = |pass: &Pass| {
			now < pass.ends && pass.site == call.site && device.signs_with( &pass.sign )
		};
		let pass = pass.filter( is_good ).ok_or_else( bad_link )?;
		let ( session , cookie ) = self.database.update( |tx| {
			// Whoever was signed out in between does not come back with it.
			let from: Option<Session> = tx.get( SESSIONS , pass.from.session.as_bytes() )?;
			let from =
				from.filter( |from| from.person == pass.from.person ).ok_or_else( bad_link )?;
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session , Way::Leaves )?;
			}
			let ( device , parent ) = ( Some( device.clone() ) , Some( pass.from.session ) );
			self.new_session(
				tx ,
				Entry { device , parent , last: from.last , ..Entry::new( pass.from.person , call ) } ,
			)
		} )?;
		let stays = cookie.stays;
		call.set_cookie = Some( cookie );
		Ok( Json::object( [
			( "app" , call.site.app.map_or( Json::Null , Json::from ) ) ,
			( "session" , session.into() ) ,
			( "shared" , ( !stays ).into() ) ,
		] ) )
	}
}
