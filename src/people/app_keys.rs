//! What a browser at an app's own address opens docs with. It is sealed with a key that
//! only that browser has, and the host gives it out at each start.

use anyhow::Result;

use super::People;
use super::sessions::still_signed_in;
use crate::json::Json;
use crate::owner::{ LONGEST_APP_KEYS , read_sealed };
use crate::store::APP_KEYS;
use crate::wire::{ Call , Input };

impl People {
	pub( super ) fn read_app_keys( &self , call: &Call ) -> Result<Json> {
		let session = call.signed_in()?.session;
		let sealed: Option<String> =
			self.database.view( |tx| tx.get( APP_KEYS , session.as_bytes() ) )?;
		Ok( Json::object( [
			( "app" , call.site.app.map_or( Json::Null , Json::from ) ) ,
			( "session" , session.into() ) ,
			( "app_keys" , sealed.into() ) ,
		] ) )
	}

	pub( super ) fn save_app_keys( &self , call: &Call , input: &Input ) -> Result<()> {
		let session = call.signed_in()?.session;
		let sealed = read_sealed( input , "app_keys" , LONGEST_APP_KEYS )?;
		self.database.update( |tx| {
			still_signed_in( tx , session )?;
			tx.put( APP_KEYS , session.as_bytes() , &sealed )
		} )
	}
}
