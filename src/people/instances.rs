use std::collections::{ BTreeMap , HashMap };
use std::fs;
use std::path::{ Path , PathBuf };
use std::sync::Arc;

use anyhow::{ Context as _ , Result , bail };
use serde::{ Deserialize , Serialize };

use super::{ People , Secrets };
use crate::collections::Collections;
use crate::disk::write_new;
use crate::encryption::{ HostKeys , InstanceKeys , Uuid };
use crate::json::Json;
use crate::locks::Locks;
use crate::store::{ ACCOUNTS , Database , INSTANCES , PEOPLE , Tx , instance_dir , private_folder };
use crate::yaml::{ self , Value };
use crate::{ log , names };

/// One set of people with data of their own.
#[ derive( Debug ) ]
pub struct Instance {
	pub id: Uuid ,
	pub name: String ,
	pub short_name: String ,
	pub database: Database ,
	pub keys: InstanceKeys ,
	pub collections: Collections ,
	pub locks: Locks ,
	pub secrets: Secrets ,
	/// Whether it is the one in which new versions are checked. People do not see it.
	pub is_test: bool ,
}

impl Instance {
	/// One that is in a folder of its own and that no host has, such as that of an export.
	pub( crate ) fn at( folder: &Path , ( id , name ): ( Uuid , &str ) , keys: &HostKeys ) -> Result<Self> {
		let keys = keys.instance( id );
		let database = Database::open_instance( folder , id , &keys )?;
		let collections =
			Collections::open( instance_dir( folder , id ).join( "collections" ) , &database )?;
		Ok( Self {
			id ,
			name: name.to_owned() ,
			short_name: names::short( name ).unwrap_or_else( || "instance".to_owned() ) ,
			database ,
			keys ,
			collections ,
			locks: Locks::default() ,
			secrets: Secrets::default() ,
			is_test: false ,
		} )
	}

	/// How every caller sees it.
	pub( crate ) fn to_json( &self ) -> Json {
		Json::object( [
			( "id" , self.id.into() ) ,
			( "name" , self.name.as_str().into() ) ,
			( "short_name" , self.short_name.as_str().into() ) ,
		] )
	}
}

/// What `host.db` has of an instance. The rest is in the instance's own
/// `config.yaml`.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Record {
	pub short_name: String ,
	#[ serde( default ) ]
	pub is_test: bool ,
}

/// Every instance that the host knows.
pub( crate ) fn instance_ids( tx: &Tx ) -> Result<Vec<Uuid>> {
	let places = tx.places( INSTANCES , &[] , None , usize::MAX )?;
	places.iter().map( |place| Ok( Uuid::from_slice( place )? ) ).collect()
}

impl People {
	/// Finds an instance.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the list.
	#[ must_use ]
	pub fn instance( &self , id: Uuid ) -> Option<Arc<Instance>> {
		self.instances.read().expect( "nothing panics with this lock" ).get( &id ).cloned()
	}

	/// Every instance, with the one for tests.
	pub( crate ) fn instances( &self ) -> Vec<Arc<Instance>> {
		let instances = self.instances.read().expect( "nothing panics with this lock" );
		instances.values().cloned().collect()
	}

	/// Every instance but the one for tests, by its short name.
	///
	/// # Panics
	///
	/// As `instance`.
	#[ must_use ]
	pub fn instance_names( &self ) -> BTreeMap<String , Uuid> {
		let instances = self.instances.read().expect( "nothing panics with this lock" );
		let real = instances.values().filter( |one| !one.is_test );
		real.map( |one| ( one.short_name.clone() , one.id ) ).collect()
	}

	pub( super ) fn add_instance( &self , instance: Instance ) {
		let mut instances = self.instances.write().expect( "nothing panics with this lock" );
		instances.insert( instance.id , Arc::new( instance ) );
	}

	/// Opens every instance in `host.db`, and copies the short names from their
	/// files.
	pub( super ) fn open_instances( &self ) -> Result<()> {
		let mut taken = HashMap::new();
		for ( place , record ) in self.database.view( |tx| tx.all::<Record>( INSTANCES ) )? {
			let id = Uuid::from_slice( &place )?;
			let mut instance = self.open_instance( id )?;
			if record.is_test {
				instance.is_test = true;
				self.add_instance( instance );
				continue;
			}
			let short_name = instance.short_name.clone();
			if let Some( other ) = taken.insert( short_name.clone() , id ) {
				bail!( "the instances {other} and {id} both have the short name {short_name}" );
			}
			if record.short_name != short_name {
				self.database.update( |tx| {
					tx.put( INSTANCES , &place , &Record { short_name , is_test: false } )
				} )?;
			}
			self.add_instance( instance );
		}
		Ok( () )
	}

	pub( super ) fn instance_file( &self , id: Uuid ) -> PathBuf {
		instance_dir( &self.settings.data_dir , id ).join( "config.yaml" )
	}

	fn open_instance( &self , id: Uuid ) -> Result<Instance> {
		let path = self.instance_file( id );
		let ( ( name , short_name ) , mut secrets ) = fs::read_to_string( &path )
			.map_err( anyhow::Error::from )
			.and_then( |text| Ok( ( read_names( &text )? , Secrets::read( &text )? ) ) )
			.with_context( || path.display().to_string() )?;
		// With one app and one instance, the owner has one file.
		if let Some( pack ) = &self.settings.pack {
			let path = pack.config_file();
			secrets = fs::read_to_string( path )
				.map_err( anyhow::Error::from )
				.and_then( |text| Secrets::read( &text ) )
				.with_context( || path.display().to_string() )?;
		}
		let keys = self.keys.instance( id );
		let database = Database::open_instance( &self.settings.data_dir , id , &keys )?;
		let folder = instance_dir( &self.settings.data_dir , id ).join( "collections" );
		let collections = Collections::open( folder , &database )?;
		let locks = Locks::default();
		Ok( Instance {
			id ,
			name ,
			short_name ,
			database ,
			keys ,
			collections ,
			locks ,
			secrets ,
			is_test: false ,
		} )
	}

	/// Makes the folder and the database of a new instance. Nobody is in it, and
	/// `host.db` does not know it yet.
	pub( super ) fn make_instance( &self , name: &str ) -> Result<Instance> {
		self.make_instance_as( Uuid::random() , name )
	}

	/// The same with the UUID that it had on another host.
	pub( super ) fn make_instance_as( &self , id: Uuid , name: &str ) -> Result<Instance> {
		let make = || {
			private_folder( &instance_dir( &self.settings.data_dir , id ) )?;
			// A text in JSON is one in YAML too.
			let text = format!( "name: {}\n" , Json::from( name ) );
			write_new( &self.instance_file( id ) , text.as_bytes() )?;
			self.open_instance( id )
		};
		make().inspect_err( |_| self.remove_instance( id ) )
	}

	/// Gives the instance in which new versions are checked, and the account of its only user, who
	/// nobody can sign in as. The first time it makes both.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// As `instance`.
	pub fn test_user( &self ) -> Result<( Arc<Instance> , Uuid )> {
		let there = {
			let instances = self.instances.read().expect( "nothing panics with this lock" );
			instances.values().find( |one| one.is_test ).cloned()
		};
		if let Some( instance ) = there {
			let accounts = self.database.view( |tx| tx.all::<super::Account>( ACCOUNTS ) )?;
			let ( place , _ ) = accounts
				.iter()
				.find( |( _ , account )| account.instance == instance.id )
				.context( "the test instance has no user" )?;
			return Ok( ( instance , Uuid::from_slice( place )? ) );
		}
		let mut made = self.make_instance( "Test" )?;
		made.is_test = true;
		let ( id , person , account ) = ( made.id , Uuid::random() , Uuid::random() );
		let name = "Test".to_owned();
		let record = Record { short_name: made.short_name.clone() , is_test: true };
		let user =
			super::Person { name: name.clone() , setup_done: true , ..super::Person::default() };
		let role = "user".to_owned();
		let own = super::Account { person , instance: id , name , role , public: None };
		self.database.update( |tx| {
			tx.put( INSTANCES , id.as_bytes() , &record )?;
			tx.put( PEOPLE , person.as_bytes() , &user )?;
			tx.put( ACCOUNTS , account.as_bytes() , &own )
		} )?;
		self.add_instance( made );
		Ok( ( self.instance( id ).context( "it was just made" )? , account ) )
	}

	/// Makes an instance for a test, with nobody in it.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_instance( &self ) -> Arc<Instance> {
		let made = self.make_instance( "Test" ).unwrap();
		let id = made.id;
		let record = Record { short_name: made.short_name.clone() , is_test: false };
		self.database.update( |tx| tx.put( INSTANCES , id.as_bytes() , &record ) ).unwrap();
		self.add_instance( made );
		self.instance( id ).unwrap()
	}

	/// Saves an account with these keys, as if its owner had signed them.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_account(
		&self ,
		id: Uuid ,
		instance: Uuid ,
		number: u64 ,
		sign: &crate::encryption::SignPublicKey ,
	) {
		use base64::Engine as _;
		let text = |raw: &[ u8 ]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode( raw );
		let seal = crate::encryption::BoxKey::random().public();
		let public = serde_json::json!( {
			"account": id.to_string() ,
			"number": number ,
			"box": text( seal.as_bytes() ) ,
			"sign": text( sign.as_bytes() ) ,
		} );
		let public = super::SignedText { text: public.to_string() , signature: String::new() };
		let account = super::Account {
			person: id ,
			instance ,
			name: "Test".to_owned() ,
			role: super::ROLE_OWNER.to_owned() ,
			public: Some( public ) ,
		};
		self.save_test_account( id , &account );
	}

	/// Makes an account that is not the owner's, and has no keys.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_member( &self , id: Uuid , instance: Uuid ) {
		let account = super::Account {
			person: id ,
			instance ,
			name: "Other".to_owned() ,
			role: "user".to_owned() ,
			public: None ,
		};
		self.save_test_account( id , &account );
	}

	/// Saves an account and its person, who have the same ID.
	#[ cfg( test ) ]
	fn save_test_account( &self , id: Uuid , account: &super::Account ) {
		let person = super::Person { name: account.name.clone() , ..super::Person::default() };
		let save = |tx: &crate::store::WriteTx| {
			tx.put( crate::store::PEOPLE , id.as_bytes() , &person )?;
			tx.put( crate::store::ACCOUNTS , id.as_bytes() , account )
		};
		self.database.update( save ).unwrap();
	}

	/// Makes a second person with an account in an instance, which no verb can do yet.
	/// Gives a link that signs them in.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_person( &self , instance: Uuid , name: &str ) -> super::links::Link {
		let id = Uuid::random();
		let person = super::Person {
			name: name.to_owned() ,
			setup_done: true ,
			..super::Person::default()
		};
		let account = super::Account {
			person: id ,
			instance ,
			name: name.to_owned() ,
			role: "user".to_owned() ,
			public: None ,
		};
		let save = |tx: &crate::store::WriteTx| {
			tx.put( crate::store::PEOPLE , id.as_bytes() , &person )?;
			tx.put( crate::store::ACCOUNTS , Uuid::random().as_bytes() , &account )
		};
		self.database.update( save ).unwrap();
		self.link_for( id )
	}

	/// Removes the files of an instance that could not be finished.
	pub( super ) fn remove_instance( &self , id: Uuid ) {
		if let Err( error ) = fs::remove_dir_all( instance_dir( &self.settings.data_dir , id ) ) {
			log!( "[error] the unfinished instance {id} is still there: {error}" );
		}
	}
}

/// Reads the name and the short name from an instance's `config.yaml`.
fn read_names( text: &str ) -> Result<( String , String )> {
	let top = yaml::parse( text )?;
	let entries = match &top.value {
		Value::Map( entries ) => entries.as_slice() ,
		_ => &[] ,
	};
	let find = |key: &str| {
		entries.iter().find( |entry| entry.key == key ).and_then( |entry| match &entry.node.value {
			Value::Text( text ) => Some( text.as_str() ) ,
			_ => None ,
		} )
	};
	let name = find( "name" ).and_then( names::clean ).context( "name must be a name" )?;
	let short_name = match find( "short_name" ) {
		None => names::short( &name ).unwrap_or_else( || "instance".to_owned() ) ,
		Some( given ) => names::short( given )
			.filter( |short| short == given )
			.context( "short_name can have only lowercase letters, digits and dashes" )? ,
	};
	Ok( ( name , short_name ) )
}
