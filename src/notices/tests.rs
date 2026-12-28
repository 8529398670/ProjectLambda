//! Something that takes notifications in place of the services, for every test.

use std::sync::{ Arc , Mutex };

use super::carry::{ Carried , Carry , Message , Push };
use super::lock;
use crate::config::Sender;
use crate::encryption::PushKey;

/// One that it took.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( crate ) struct Got {
	/// The endpoint of a browser, or the service and the key of the person there.
	pub to: String ,
	pub text: String ,
}

/// Takes all of them, unless a test says something else.
#[ derive( Clone , Default ) ]
pub( crate ) struct Postman {
	got: Arc<Mutex<Vec<Got>>> ,
	says: Arc<Mutex<Option<Carried>>> ,
}

impl Postman {
	pub fn say( &self , carried: Option<Carried> ) {
		*lock( &self.says ) = carried;
	}

	/// What came since the last time, in the order of whom it was for.
	pub fn heard( &self ) -> Vec<Got> {
		let mut got: Vec<_> = lock( &self.got ).drain( .. ).collect();
		got.sort_by( |one , other| ( &one.to , &one.text ).cmp( &( &other.to , &other.text ) ) );
		got
	}

	fn take( &self , to: String , text: String ) -> Carried {
		if let Some( carried ) = &*lock( &self.says ) {
			return carried.clone();
		}
		lock( &self.got ).push( Got { to , text } );
		Carried::Taken
	}
}

impl Carry for Postman {
	fn push( &self , push: &Push<'_> , _: &PushKey , _: &str ) -> Carried {
		self.take( push.endpoint.to_owned() , push.body.clone() )
	}

	fn message( &self , to: &Sender , user: &str , message: &Message ) -> Carried {
		let text = format!( "{}|{}|{}" , message.title , message.text , message.link );
		self.take( format!( "{} {user}" , to.kind ) , text )
	}
}
