//! What the screen Backups asks for.

use anyhow::Result;

use super::Manage;
use crate::json::Json;
use crate::wire::{ Call , Failure , Input };

impl Manage {
	pub( super ) fn all_backups( &self , _: &Call , _: &Input ) -> Result<Json> {
		self.backups.show()
	}

	/// Has one made as soon as the machine asks what to do.
	pub( super ) fn start_backup( &self , _: &Call , _: &Input ) -> Result<Json> {
		let problem = self.backups.want()?.err();
		Ok( Json::object( [ ( "problem" , problem.map( str::to_owned ).into() ) ] ) )
	}

	/// Takes the code at the end of what `host save-keys` printed.
	pub( super ) fn confirm_keys( &self , _: &Call , input: &Input ) -> Result<Json> {
		if !self.backups.confirm( input.text( "code" )? )? {
			let problem = "This is not the code of the keys that were saved last.";
			return Err( Failure::bad_input( "code" , problem ).into() );
		}
		Ok( Json::object( [] ) )
	}
}
