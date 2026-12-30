//! What the host saves of each job.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail };
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::actions;
use crate::api_keys::Opener;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::Ending;
use crate::lambdas::Keyed;
use crate::schedules::Alone;
use crate::store::{ Database , JOB_DATA , JOBS , Tx , WriteTx };
use crate::wire::{ Access , Failure , Reach };

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum State {
	Waiting ,
	Running ,
	Finished ,
	Failed ,
	Cancelled ,
}

impl State {
	pub fn name( self ) -> &'static str {
		match self {
			Self::Waiting => "waiting" ,
			Self::Running => "running" ,
			Self::Finished => "finished" ,
			Self::Failed => "failed" ,
			Self::Cancelled => "cancelled" ,
		}
	}

	pub fn is_end( self ) -> bool {
		!matches!( self , Self::Waiting | Self::Running )
	}
}

/// Whoever started a job, as far as its lambda gets something from them.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct From {
	pub piece: Uuid ,
	pub name: String ,
	pub repo: String ,
	/// Each collection that they reached, and whether they could write there.
	pub collections: BTreeMap<String , bool> ,
	/// Those where they could only add something.
	#[ serde( default , skip_serializing_if = "BTreeSet::is_empty" ) ]
	pub adds: BTreeSet<String> ,
}

impl From {
	/// Notes what a caller reached.
	pub fn of(
		piece: Uuid ,
		( name , repo ): ( &str , &str ) ,
		reached: &BTreeMap<String , Access> ,
	) -> Self {
		let ( adds , others ): ( Vec<_> , Vec<_> ) =
			reached.iter().partition( |( _ , access )| **access == Access::Add );
		let writes = |access: &Access| *access == Access::Write;
		Self {
			piece ,
			name: name.to_owned() ,
			repo: repo.to_owned() ,
			collections: others
				.into_iter()
				.map( |( name , access )| ( name.clone() , writes( access ) ) )
				.collect() ,
			adds: adds.into_iter().map( |( name , _ )| name.clone() ).collect() ,
		}
	}

	/// The same as it was noted.
	pub fn reached( &self ) -> BTreeMap<String , Access> {
		let access = |writes: bool| if writes { Access::Write } else { Access::Read };
		let others = self.collections.iter();
		others
			.map( |( name , writes )| ( name.clone() , access( *writes ) ) )
			.chain( self.adds.iter().map( |name| ( name.clone() , Access::Add ) ) )
			.collect()
	}
}

/// A doc that a job was started for.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct About {
	pub collection: String ,
	pub id: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Record {
	/// The name that whoever started it lists the lambda by.
	pub lambda: String ,
	/// The lambda itself, for its logs.
	pub lambda_id: Uuid ,
	pub account: Uuid ,
	pub from: From ,
	/// The page that all of it began with.
	pub page: Uuid ,
	pub action: Uuid ,
	/// The app it began in.
	pub app: Uuid ,
	/// What its changes are a part of.
	pub within: actions::About ,
	pub depth: usize ,
	pub about: Vec<About> ,
	/// Whether anything in it can come from end-to-end docs. Then its input is not saved, and
	/// its result only sealed for the account.
	pub is_keyed: bool ,
	pub state: State ,
	pub created_at: Timestamp ,
	pub started_at: Option<Timestamp> ,
	pub ended_at: Option<Timestamp> ,
	pub tries: u32 ,
	/// How many times the host ended in the middle of it.
	pub crashes: u32 ,
	/// Whether it goes before those that never ran, because a stop of the host broke it off.
	pub is_first: bool ,
	/// Until when its result is kept.
	pub kept_until: Option<Timestamp> ,
	/// What its input or its result takes, in bytes.
	pub size: u64 ,
	/// What went wrong, unless that can come from end-to-end docs.
	pub code: Option<String> ,
	/// The API key that it was started with.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub key: Option<Uuid> ,
	/// The schedule or trigger that started it. Its ID is the key too.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub alone: Option<Alone> ,
	/// Whether its lambda reaches no more than what started it.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_tight: bool ,
	/// Whether nothing of what its lambda does is kept, because that adds to end-to-end
	/// collections. Its input is saved until it has run.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_quiet: bool ,
	/// The doc that its lambda brings files into, by the name of the collection and its ID.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub into: Option<( String , String )> ,
	/// Who hears that it ended.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub callback: Option<Callback> ,
}

/// What is called once a job has ended.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum Callback {
	/// A lambda, by the name that whoever started the job lists it by.
	Lambda( String ) ,
	/// An outgoing webhook of the instance, by its name.
	Webhook( String ) ,
}

impl Record {
	/// What its lambda gets from whoever started it.
	pub fn reach(
		&self ,
		instance: Uuid ,
		keyed: Option<&Arc<Keyed>> ,
		opener: Option<&Arc<Opener>> ,
	) -> Reach {
		Reach {
			instance ,
			account: self.account ,
			app: self.app ,
			collections: self.from.reached() ,
			lambdas: [ self.lambda.clone() ].into() ,
			piece: self.from.piece ,
			name: self.from.name.clone() ,
			repo: self.from.repo.clone() ,
			trial: None ,
			secrets: Default::default() ,
			accounts: Default::default() ,
			run: None ,
			is_keyed: self.is_private() ,
			keyed: keyed.cloned() ,
			// It goes on after the page is closed.
			ending: Ending::default() ,
			visit: None ,
			key: self.key ,
			alone: self.alone ,
			is_tight: self.is_tight ,
			opener: opener.cloned() ,
			fetcher: None ,
		}
	}

	/// Whether nothing can be kept or told of what came out of it.
	pub fn is_private( &self ) -> bool {
		self.is_keyed || self.is_quiet
	}

	/// Notes how it ended.
	pub fn end( &mut self , state: State , code: Option<String> , now: Timestamp , keep: Duration ) {
		( self.state , self.code , self.ended_at ) = ( state , code , Some( now ) );
		let keep = SignedDuration::try_from( keep ).unwrap_or( SignedDuration::MAX );
		self.kept_until = Some( now.checked_add( keep ).unwrap_or( Timestamp::MAX ) );
	}

	/// Whether its result was kept for long enough.
	pub fn is_old( &self , now: Timestamp ) -> bool {
		self.kept_until.is_some_and( |until| until <= now )
	}

	/// Whether nothing has to say any more that there was such a job.
	pub fn is_forgotten( &self , now: Timestamp , known: SignedDuration ) -> bool {
		let ended = self.kept_until.or( self.ended_at );
		ended.is_some_and( |ended| now.duration_since( ended ) > known )
	}

	/// Why there never was a result, if the host ended the job itself.
	pub fn host_failure( &self ) -> Option<Failure> {
		// Until its end is old. A lambda can give these codes too.
		self.kept_until?;
		let own = [ Failure::cancelled() , Failure::keys_lost() , Failure::host_restarted() ];
		own.into_iter()
			.find( |failure| self.code.as_deref() == Some( &*failure.code ) )
			.or_else( || self.code.is_some().then( Failure::host_failed ) )
	}

	/// Whether a page or lambda can see it: those that belong to the page it began with, and
	/// those that could have started it with the same rights.
	pub fn is_for( &self , reach: &Reach ) -> bool {
		let page = reach.run.as_ref().map_or( reach.piece , |run| run.page );
		let reaches = |( name , writes ): ( &String , &bool )| {
			reach.collections.get( name ).is_some_and( |own| *own == Access::Write || !writes )
		};
		let could_start = reach.repo == self.from.repo
			&& reach.lambdas.contains( &self.lambda )
			&& self.from.collections.iter().all( reaches )
			&& self.from.adds.iter().all( |name| {
				reach.collections.get( name ).is_some_and( |own| *own != Access::Read )
			});
		reach.account == self.account && ( page == self.page || could_start )
	}
}

/// What came out of a job.
#[ derive( Serialize , Deserialize ) ]
pub enum Output {
	/// As JSON, with the result or the error.
	Open( String ) ,
	/// The same, sealed for this key of the account, in Base64url.
	Sealed { key_number: u64 , sealed: String } ,
}

/// What is saved besides the record, each at a place of its own.
#[ derive( Clone , Copy ) ]
pub enum Data {
	Input = 0 ,
	Note = 1 ,
	Output = 2 ,
	/// Where its record is.
	Place = 3 ,
}

impl Output {
	/// What it takes, in bytes.
	pub fn size( &self ) -> u64 {
		let ( Self::Open( text ) | Self::Sealed { sealed: text , .. } ) = self;
		text.len() as u64
	}
}

impl Data {
	fn place( self , job: Uuid ) -> Vec<u8> {
		[ job.as_bytes() , &[ self as u8 ][ .. ] ].concat()
	}

	pub fn read<T: serde::de::DeserializeOwned>( self , tx: &Tx , job: Uuid ) -> Result<Option<T>> {
		tx.get( JOB_DATA , &self.place( job ) )
	}

	pub fn save<T: Serialize>( self , tx: &WriteTx , job: Uuid , value: &T ) -> Result<()> {
		tx.replace( JOB_DATA , &self.place( job ) , value )
	}
}

/// Removes everything that is saved besides the record.
pub fn drop_data( tx: &WriteTx , job: Uuid ) -> Result<()> {
	for data in [ Data::Input , Data::Note , Data::Output ] {
		tx.delete( JOB_DATA , &data.place( job ) )?;
	}
	Ok( () )
}

/// Where a job is among all of them: those of one account together, the newest first.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Place {
	account: Uuid ,
	/// In milliseconds since 1970.
	created: u64 ,
	pub job: Uuid ,
}

impl Place {
	pub fn new( job: Uuid , record: &Record ) -> Self {
		let created = u64::try_from( record.created_at.as_millisecond() ).unwrap_or_default();
		Self { account: record.account , created , job }
	}

	pub fn bytes( self ) -> Vec<u8> {
		[
			self.account.as_bytes() ,
			&( u64::MAX - self.created ).to_be_bytes()[ .. ] ,
			self.job.as_bytes() ,
		]
		.concat()
	}

	/// Reads the ID of the job in a place.
	pub fn job_in( place: &[ u8 ] ) -> Result<Uuid> {
		Ok( Uuid::from_slice( place.get( 24.. ).context( "the place of a job" )? )? )
	}
}

pub fn save( tx: &WriteTx , job: Uuid , record: &Record ) -> Result<()> {
	let place = Place::new( job , record ).bytes();
	Data::Place.save( tx , job , &place )?;
	tx.put( JOBS , &place , record )
}

/// Saves what the host holds of a job that has not ended, which is the newest there is. One that ended
/// or is gone meanwhile stays so.
pub fn save_live( tx: &WriteTx , job: Uuid , record: &Record ) -> Result<()> {
	if find_record( tx , job )?.is_some_and( |saved| !saved.state.is_end() ) {
		save( tx , job , record )?;
	}
	Ok( () )
}

pub fn find_record( tx: &Tx , job: Uuid ) -> Result<Option<Record>> {
	let place: Option<Vec<u8>> = Data::Place.read( tx , job )?;
	place.map_or( Ok( None ) , |place| tx.get( JOBS , &place ) )
}

/// Removes the record too.
pub fn forget( tx: &WriteTx , job: Uuid , record: &Record ) -> Result<()> {
	drop_data( tx , job )?;
	tx.delete( JOB_DATA , &Data::Place.place( job ) )?;
	tx.delete( JOBS , &Place::new( job , record ).bytes() )
}

/// Writes what came out of a job, for the disk and for the shell.
pub fn write_outcome( result: &Result<Json , Failure> ) -> String {
	let outcome = match result {
		Ok( result ) => return format!( "{{\"result\":{result}}}" ) ,
		Err( failure ) => {
			[ ( "status" , u64::from( failure.status ).into() ) , ( "error" , failure.to_json() ) ]
		}
	};
	Json::object( outcome ).to_string()
}

pub fn read_outcome( outcome: Json ) -> Result<Result<Json , Failure>> {
	let Json::Object( mut outcome ) = outcome else { bail!( "the result of a job" ) };
	if let Some( result ) = outcome.remove( "result" ) {
		return Ok( Ok( result ) );
	}
	let ( status , error ) = ( outcome.remove( "status" ) , outcome.remove( "error" ) );
	let ( Some( Json::Number( status ) ) , Some( Json::Object( error ) ) ) = ( status , error ) else {
		bail!( "the error of a job" );
	};
	Ok( Err( Failure::read( status.parse()? , error ).context( "the error of a job" )? ) )
}

/// What the jobs of an account take of what it can store, in bytes.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn size_of( tx: &Tx , account: Uuid ) -> Result<u64> {
	let all = tx.list::<Record>( JOBS , account.as_bytes() , None , usize::MAX )?;
	Ok( all.iter().map( |( _ , record )| record.size ).sum() )
}

/// Ends every job that had not ended, after a restore. Each may have run to its end since then, so
/// none starts again by itself.
pub( crate ) fn end_all( database: &Database , at: Timestamp ) -> Result<()> {
	database.update( |tx| {
		for ( place , mut record ) in tx.all::<Record>( JOBS )? {
			if !record.state.is_end() {
				let id = Place::job_in( &place )?;
				let code = Some( Failure::host_restarted().code.to_string() );
				record.end( State::Failed , code , at , super::USUAL_KEEP );
				record.size = 0;
				drop_data( tx , id )?;
				save( tx , id , &record )?;
			}
		}
		Ok( () )
	})
}
