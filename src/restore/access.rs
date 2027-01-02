//! What a backup cannot know: who may no longer get in since then, and what was deleted for good.

use std::collections::{ BTreeMap , HashSet };
use std::fs::{ self , File };
use std::io::{ BufReader , Read };
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result , ensure };
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

use super::open::Opened;
use super::{ names_in , read_record };
use crate::apps;
use crate::backup::early::{ self , Kind };
use crate::backup::keys::Saved;
use crate::backup::standing::Standing;
use crate::backup::{ ACCESS , LISTS_IN , Sent , What , last_access };
use crate::carry;
use crate::disk::Space;
use crate::docs::{ self , Docs , Lost };
use crate::encryption::{ HostKeys , RecordKey , SealedKind , Uuid , open_record };
use crate::hooks;
use crate::jobs;
use crate::lists;
use crate::owner;
use crate::people::start_over::sort_after_restore;
use crate::people::{ self , People , end_invites };
use crate::runner::ProcessRunner;
use crate::schedules;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , APP_KEYS , Bucket , CALLBACKS , Database , GONE_ACCOUNTS ,
	HOST_FILE , IMAGES , KNOWN_PEOPLE , LINKS , NOTICES_WAITING , PASSKEYS , PASSWORDS , PEOPLE ,
	PERSON_HOLDERS , PERSON_KEYS , PERSON_LISTS , PERSON_PUBLIC , PERSON_RECOVERY , PUSH_DEVICES ,
	SECONDS , SESSIONS , VOUCHERS , instance_dir ,
};
use crate::wire::Limits;

/// What the first part of a file about access says.
#[ derive( Deserialize ) ]
struct About {
	number: u64 ,
	at: Timestamp ,
	gone: Vec<Gone> ,
	/// What came back with an import since an earlier file said that it is gone.
	#[ serde( default ) ]
	back: Vec<Gone> ,
	/// A file from before there was this does not say it.
	#[ serde( default ) ]
	standing: Option<Standing> ,
	/// Every instance that was there, and when it was put away. As above.
	#[ serde( default ) ]
	instances: Option<BTreeMap<Uuid , Option<Timestamp>>> ,
}

#[ derive( Clone , Copy , Debug , Deserialize ) ]
pub struct Gone {
	instance: Uuid ,
	collection: Uuid ,
	kind: Kind ,
	id: Uuid ,
}

/// The records of an access file, open, by their bucket.
type Records = BTreeMap<&'static str , Vec<( Vec<u8> , Value )>>;

/// Everything from later than the backup.
#[ derive( Default ) ]
pub struct Access {
	/// The records of the last file, open, by their bucket.
	records: Option<Records> ,
	/// Those about the lists of each instance.
	lists: BTreeMap<Uuid , Records> ,
	/// What still stood, if anything says that.
	standing: Option<Standing> ,
	/// The instances that were there, and when each was put away, if anything says that.
	pub instances: Option<BTreeMap<Uuid , Option<Timestamp>>> ,
	/// With the number and the time of the file that says it.
	pub gone: Vec<( Gone , Option<u64> , Timestamp )> ,
	/// The files themselves, by their names.
	pub files: Vec<( String , Sent )> ,
	/// What is not there or does not open.
	pub missing: Vec<String> ,
	/// The number of the last file about access, if the host itself still knew it.
	pub last: u64 ,
	/// The sessions that go on. After a backup there are none, because nobody knows which of them
	/// ended since.
	signed_in: HashSet<Vec<u8>> ,
	/// Whether it is still the same machine, with all that was built there.
	is_here: bool ,
}

impl Access {
	/// Reads the same from the data that is replaced on this machine.
	///
	/// # Errors
	///
	/// If something of it does not open.
	pub fn from_here( data_dir: &Path , keys: &HostKeys ) -> Result<Self> {
		let host = Database::open_host( data_dir , keys )?;
		let mut found = Self { is_here: true , ..Self::default() };
		let mut standing = Standing::default();
		let instances = host.view( |tx| {
			owner::check_lists( tx )?;
			let mut records = Records::new();
			for bucket in ACCESS {
				records.insert( bucket.name() , tx.all( bucket )? );
			}
			found.records = Some( records );
			standing = Standing::of_host( tx )?;
			found.last = last_access( tx )?;
			found.signed_in = tx.places( SESSIONS , &[] , None , usize::MAX )?.into_iter().collect();
			people::instances_there( tx )
		})?;
		for &instance in instances.keys() {
			let database =
				Database::open_instance( data_dir , instance , &keys.instance( instance ) )?;
			// What cannot be read has no webhook that still stands.
			let settings = instance_dir( data_dir , instance ).join( "config.yaml" );
			let webhooks = fs::read_to_string( settings ).map_err( anyhow::Error::from );
			let webhooks = webhooks.and_then( |text| hooks::read( &text ) ).unwrap_or_default();
			let lists = database.view( |tx| {
				standing.add( instance , tx , &webhooks )?;
				let all = lists::BUCKETS.iter();
				all.map( |bucket| Ok( ( bucket.name() , tx.all( *bucket )? ) ) ).collect()
			})?;
			found.lists.insert( instance , lists );
			for ( id , early ) in database.view( early::all )? {
				if early.is_back {
					continue;
				}
				let gone =
					Gone { instance , collection: early.collection , kind: early.kind , id };
				found.gone.push( ( gone , early.sent , early.at ) );
			}
		}
		( found.standing , found.instances ) = ( Some( standing ) , Some( instances ) );
		Ok( found )
	}
}

/// Reads the files that came after the backup.
pub fn read( from: &Path , keys: &[ Saved ] , folder: &Path , own: &HostKeys ) -> Result<Access> {
	let last = Database::open_host( folder , own )?.view( last_access )?;
	let mut found = Access::default();
	let mut next = last + 1;
	for name in names_in( &from.join( "access" ) )? {
		// The host gives them no other names, and only these are in the order of their numbers.
		let number = name.parse().ok().filter( |number| name.len() == 12 && *number > last );
		let Some( number ) = number.filter( |number| format!( "{number:012}" ) == name ) else {
			continue;
		};
		if next + 1 < number {
			let until = number - 1;
			found.missing.push( format!( "access/{next:012} to {until:012}: they are missing" ) );
		} else if next < number {
			found.missing.push( format!( "access/{next:012}: it is missing" ) );
		}
		next = number + 1;
		let name = format!( "access/{name}" );
		match open( &from.join( &name ) , keys , number ) {
			Ok( ( about , records , lists , ( size , md5 ) ) ) => {
				( found.records , found.lists ) = ( Some( records ) , lists );
				( found.standing , found.instances ) = ( about.standing , about.instances );
				let is_back = |one: &Gone| {
					about.back
						.iter()
						.any( |back| ( back.instance , back.id ) == ( one.instance , one.id ) )
				};
				found.gone.retain( |( one , .. )| !is_back( one ) );
				found.gone
					.extend( about.gone.into_iter().map( |one| ( one , Some( number ) , about.at ) ) );
				let what = What::Access( number );
				// Which key it is sealed to matters only to whoever sends it again.
				let ( hash , key ) = ( String::new() , None );
				let sent = Sent { what , at: about.at , is_there: true , size , md5 , hash , key };
				found.files.push( ( name , sent ) );
			}
			Err( error ) => found.missing.push( format!( "{name}: {error:#}" ) ) ,
		}
	}
	Ok( found )
}

type Read1 = ( About , Records , BTreeMap<Uuid , Records> , ( u64 , String ) );

fn open( path: &Path , keys: &[ Saved ] , number: u64 ) -> Result<Read1> {
	let ( opened , own ) = Opened::new( BufReader::new( File::open( path )? ) , SealedKind::Access , keys )?;
	// They are sealed with the secret that the host had then.
	let secrets = HostKeys::new( keys[ own ].secret.clone() );
	let mut tar = tar::Archive::new( opened );
	let ( mut about , mut records , mut lists ) = ( None::<About> , none_of( &ACCESS ) , BTreeMap::new() );
	for entry in tar.entries()? {
		let mut entry = entry?;
		let name = entry.path()?.to_str().unwrap_or_default().to_owned();
		if name == HOST_FILE {
			open_all( &mut entry , &secrets.records , &mut records )?;
		} else if let Some( id ) = name.strip_prefix( LISTS_IN ) {
			let ( id , mut own ) = ( id.parse()? , none_of( &lists::BUCKETS ) );
			open_all( &mut entry , &secrets.instance( id ).records , &mut own )?;
			lists.insert( id , own );
		} else {
			let mut text = Vec::new();
			entry.read_to_end( &mut text )?;
			about = Some( serde_json::from_slice( &text )? );
		}
	}
	let mut opened = tar.into_inner();
	std::io::copy( &mut opened , &mut std::io::sink() )?;
	let about = about.context( "it does not say what it is" )?;
	ensure!( about.number == number , "it is number {}" , about.number );
	// The file says nothing of an instance without any lists.
	Ok( ( about , records , lists , opened.sent() ) )
}

fn none_of( buckets: &[ Bucket ] ) -> Records {
	buckets.iter().map( |bucket| ( bucket.name() , Vec::new() ) ).collect()
}

fn open_all( from: &mut impl Read , key: &RecordKey , into: &mut Records ) -> Result<()> {
	while let Some( ( bucket , place , value ) ) = read_record( from )? {
		let own = into.get_mut( &*bucket ).context( "it has something else" )?;
		let raw = open_record( key , &bucket , &place , &value )?;
		own.push( ( place , serde_json::from_slice( &raw )? ) );
	}
	Ok( () )
}

/// What is not as it was in the backup.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub struct Applied {
	/// How many docs, files, collections and instances had been deleted for good since then.
	pub gone: usize ,
	/// How many webhooks, boxes, services and sites were taken away or changed since then.
	pub ended: usize ,
	/// How many schedules had a run that was due before now. It can have happened.
	pub schedules: usize ,
	/// How many messages of outgoing webhooks waited. They can have gone out since then.
	pub messages: usize ,
}

/// Brings what was put back up to date, ends everything that ran, and says what that changed.
pub fn apply( folder: &Path , keys: &HostKeys , access: &Access , at: Timestamp ) -> Result<Applied> {
	let host = Database::open_host( folder , keys )?;
	if let Some( records ) = &access.records {
		take_records( &host , records )?;
	}
	host.update( |tx| {
		for bucket in [ SESSIONS , APP_KEYS , PUSH_DEVICES , NOTICES_WAITING ] {
			for place in tx.places( bucket , &[] , None , usize::MAX )? {
				if !access.signed_in.contains( &place ) {
					tx.delete( bucket , &place )?;
				}
			}
		}
		tx.delete_all( LINKS , &[] )?;
		end_invites( tx )?;
		if !access.is_here {
			tx.delete_all( IMAGES , &[] )?;
		}
		carry::pause_mirrors( tx )?;
		sort_after_restore( tx )
	})?;
	let settings = people::Settings {
		address: String::new() ,
		data_dir: folder.to_owned() ,
		link_lasts: Duration::ZERO ,
		signing_in: Default::default() ,
		invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
		links: Default::default() ,
		limits: Default::default() ,
		has_backups: false ,
		pack: None ,
	};
	let people = Arc::new( People::open( settings , host , keys.clone() )? );
	let settings = docs::Settings {
		data_dir: folder.to_owned() ,
		space: Space::new( folder , u64::MAX , Arc::new( ProcessRunner::default() ) ) ,
		limits: Limits { doc: 0 , call: 0 , batch: 0 , piece: 0 } ,
		time: docs::LONGEST ,
	};
	let docs = Docs::new( settings , Arc::clone( &people ) );
	let mut applied = Applied::default();
	if let Some( there ) = &access.instances {
		for instance in people.instances() {
			match there.get( &instance.id ) {
				Some( removed ) if *removed == instance.removed() => {}
				Some( removed ) => people.mark_removed( &instance , *removed )? ,
				None => {
					apps::leave( &people , folder , &instance , at )?;
					people.purge_instance( &instance )?;
					applied.gone += 1;
				}
			}
		}
	}
	if let Some( standing ) = &access.standing {
		applied.ended = standing.keep( &people , at )?;
	}
	// The lists are those of the backup now, and who is covered can be too.
	people.settle_links()?;
	for instance in people.instances() {
		jobs::end_all( &instance.database , at )?;
		applied.schedules += schedules::after_restore( &instance.database , Timestamp::now() )?;
		applied.messages += instance.database.update( |tx| {
			let count = tx.places( CALLBACKS , &[] , None , usize::MAX )?.len();
			tx.delete_all( CALLBACKS , &[] )?;
			Ok( count )
		})?;
		if let Some( records ) = access.lists.get( &instance.id ) {
			let here: HashSet<_> = people
				.database()
				.view( |tx| people::current_accounts_in( tx , instance.id ) )?
				.into_iter()
				.collect();
			let is_here = |account| here.contains( &account );
			instance.database.update( |tx| lists::replace( tx , records , is_here , at ) )?;
		}
		let own = access.gone.iter().filter( |( gone , .. )| gone.instance == instance.id );
		let own: Vec<_> = own
			.map( |( gone , number , at )| {
				let Gone { kind , collection , id , .. } = *gone;
				Lost { kind , collection , id , at: *at , number: *number }
			})
			.collect();
		applied.gone += docs.lose( &instance , &own )?;
	}
	docs.sort_for_owner()?;
	Ok( applied )
}

fn take_records( host: &Database , records: &Records ) -> Result<()> {
	host.update( |tx| {
		let mut own: HashSet<_> =
			tx.places( ACCOUNTS , &[] , None , usize::MAX )?.into_iter().collect();
		own.extend( tx.places( GONE_ACCOUNTS , &[] , None , usize::MAX )? );
		let people: HashSet<_> = tx.places( PEOPLE , &[] , None , usize::MAX )?.into_iter().collect();
		// An account that came later has no instance here, and neither docs nor a person.
		let is_known = |bucket: Bucket , place: &[ u8 ]| match bucket {
			ACCOUNTS | GONE_ACCOUNTS => own.contains( place ) ,
			ACCOUNT_KEYS | ACCOUNT_PUBLIC => owner::read_place( place )
				.is_ok_and( |( account , _ )| own.contains( account.as_bytes() ) ) ,
			PERSON_KEYS => place.split_at_checked( 16 ).is_some_and( |( person , place )| {
				people.contains( person )
					&& place.get( ..16 ).is_some_and( |account| own.contains( account ) )
			}) ,
			PERSON_LISTS | PERSON_HOLDERS | PERSON_RECOVERY | PERSON_PUBLIC | KNOWN_PEOPLE
			| VOUCHERS | SECONDS | PASSWORDS | PASSKEYS => {
				place.get( ..16 ).is_some_and( |person| people.contains( person ) )
			}
			_ => true ,
		};
		for bucket in ACCESS {
			// A file from before there was this bucket says nothing about it.
			let Some( all ) = records.get( bucket.name() ) else { continue };
			tx.delete_all( bucket , &[] )?;
			for ( place , value ) in all {
				if is_known( bucket , place ) {
					tx.put( bucket , place , value )?;
				}
			}
		}
		Ok( () )
	})
}
