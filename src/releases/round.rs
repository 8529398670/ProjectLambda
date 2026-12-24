//! One look at everything in the repos: what is new, what belongs together, and how each of these
//! sets gets to be live. Nothing here is lost when the host stops, because all of it starts again
//! from what the database has, and what was built is used again.

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::sync::Arc;

use anyhow::Result;
use bytes::Bytes;
use jiff::Timestamp;

use super::engine::{ Done , Engine , Work , set_done };
use super::record::{ self , Part , Release , State };
use crate::encryption::{ Uuid , code_hash };
use crate::log;
use crate::pieces::read::MOST_PAGES;
use crate::pieces::records::{ Failed , Record };
use crate::pieces::{ Code , Piece , PieceKind , Trial , gather };
use crate::repos::{ Snapshot , Snapshots };
use crate::store::REPOS;

/// A page or a lambda whose newest version is not live.
struct Target {
	repo: String ,
	/// The repo and the folder.
	name: String ,
	id: Option<Uuid> ,
	/// There is none if it cannot be read.
	piece: Option<Arc<Piece>> ,
	/// The lambdas it calls, or did before it broke.
	lists: BTreeSet<String> ,
	problem: Option<String> ,
	/// What the owner should know, but that stops nothing.
	note: Option<String> ,
}

impl Target {
	fn is_called( &self , name: &str , id: Option<Uuid> ) -> bool {
		self.name == name || ( id.is_some() && self.id == id )
	}
}

impl Engine {
	/// Releases everything that is new. It says no if it was cut off. What came in between is left
	/// for the next one, and noted.
	pub( super ) fn round( &self , work: &mut Work ) -> Result<bool> {
		work.newer.clear();
		let snapshots = work.repos.snapshots();
		let mut targets = self.read( work , &snapshots )?;
		for set in sets( &targets , |name| self.pieces().id_of( name ) ) {
			let mut set: Vec<&mut Target> = pick( &mut targets , &set );
			if !self.release( work , &mut set )? && self.is_cut_off( work ) {
				return Ok( false );
			}
		}
		for ( repo , snapshot ) in &snapshots {
			if work.newer.contains( repo ) {
				continue;
			}
			let Some( release ) = work.releases.get_mut( repo ) else { continue };
			if release.ended.is_none() {
				release.ended = Some( Timestamp::now() );
				self.database().update( |tx| record::put( tx , repo , release ) )?;
				set_done( self.database() , repo , &snapshot.commit )?;
				work.repos.set_done( repo , &snapshot.commit )?;
			}
		}
		self.pieces().prune( self.database() )?;
		Ok( true )
	}

	/// Compares all repos with what is live.
	fn read( &self , work: &mut Work , snapshots: &Snapshots ) -> Result<Vec<Target>> {
		let repos = work.repos.problems();
		let known = self.pieces().records( self.database() )?;
		let gone: Vec<_> = known
			.iter()
			.filter( |( _ , record )| record.live.is_some() && !repos.contains_key( &record.repo ) )
			.collect();
		for ( _ , record ) in &gone {
			log!( "[releases] {} is not live any more, because its repo is not" , record.folder() );
		}
		let mut is_changed = !gone.is_empty();
		let gone: Vec<_> = gone.into_iter().map( |( id , _ )| *id ).collect();
		self.pieces().end( self.database() , &gone )?;

		let mut targets = Vec::new();
		for ( repo , snapshot ) in snapshots {
			let newest = self.database().view( |tx| Ok( record::all( tx , repo )?.pop() ) )?;
			let release = newest
				.filter( |release| release.commit == snapshot.commit )
				.unwrap_or_else( || Release::new( snapshot.commit.clone() ) );
			work.releases.insert( repo.clone() , release );
			is_changed |= self.settle_folders( work , snapshots , repo , snapshot )?;
		}
		if is_changed {
			self.publish()?;
		}
		for ( repo , snapshot ) in snapshots {
			self.read_repo( work , snapshots , ( repo , snapshot ) , &mut targets )?;
		}
		Ok( targets )
	}

	/// Finds the folders that have another name now, and ends those that are gone.
	fn settle_folders(
		&self ,
		work: &mut Work ,
		snapshots: &Snapshots ,
		repo: &str ,
		snapshot: &Snapshot ,
	) -> Result<bool> {
		let folders = folders_of( snapshot );
		let known: Vec<_> = self
			.pieces()
			.records( self.database() )?
			.into_iter()
			.filter( |( _ , one )| one.repo == repo )
			.collect();
		let mut new: Vec<_> = folders
			.keys()
			.filter( |( path , kind )| {
				!known.iter().any( |( _ , one )| one.path == *path && one.kind == *kind )
			} )
			.collect();
		let ( mut gone , mut is_changed ) = ( Vec::new() , false );
		for ( id , record ) in known {
			if record.live.is_none() || folders.contains_key( &( record.path.clone() , record.kind ) )
			{
				continue;
			}
			is_changed = true;
			let now = self.new_place( work , snapshots , snapshot , &record , &new )?;
			if let Some( path ) = now {
				log!( "[releases] {} is {repo}/{path} now" , record.folder() );
				self.pieces().rename( self.database() , id , &path )?;
				new.retain( |( one , _ )| *one != path );
				continue;
			}
			gone.push( id );
			let ( name , reason ) = ( record.folder() , "its folder is gone".to_owned() );
			let part = Part {
				name ,
				id: Some( id ) ,
				version: None ,
				state: State::Gone ,
				reason: Some( reason ) ,
				set: None ,
			};
			self.put_part( work , repo , part )?;
		}
		self.pieces().end( self.database() , &gone )?;
		Ok( is_changed )
	}

	/// Where the files of a folder that is gone are now, if more than half of them are in one
	/// that is new.
	fn new_place(
		&self ,
		work: &Work ,
		snapshots: &Snapshots ,
		snapshot: &Snapshot ,
		record: &Record ,
		new: &[ &( String , PieceKind ) ] ,
	) -> Result<Option<String>> {
		let mut new = new.iter().filter( |( _ , kind )| *kind == record.kind ).peekable();
		let Some( live ) = record.live.filter( |_| new.peek().is_some() ) else { return Ok( None ) };
		let Ok( mut old ) = self.pieces().code( live ) else { return Ok( None ) };
		old.files.retain( |path , _| !path.starts_with( "shared/" ) );
		let done: Option<Done> =
			self.database().view( |tx| tx.get( REPOS , record.repo.as_bytes() ) )?;
		// Git also finds files that were moved and changed.
		let moved = done
			.and_then( |done| work.repos.moved( &record.repo , &done.commit , &snapshot.commit ) )
			.unwrap_or_default();
		let is_there = |path: &str| {
			let ( from , to ) = ( format!( "{}/" , record.path ) , format!( "{path}/" ) );
			let count = moved
				.iter()
				.filter( |one| one.0.starts_with( &from ) && one.1.starts_with( &to ) )
				.count();
			count * 2 > old.files.len()
				|| gather( snapshots , &record.repo , path , record.kind )
					.is_ok_and( |package| Code::is_mostly( &old , &package.code ) )
		};
		Ok( new.map( |( path , _ )| path ).find( |path| is_there( path ) ).cloned() )
	}

	/// Finds what is not live in one repo.
	fn read_repo(
		&self ,
		work: &mut Work ,
		snapshots: &Snapshots ,
		( repo , snapshot ): ( &str , &Snapshot ) ,
		targets: &mut Vec<Target> ,
	) -> Result<()> {
		let known: HashMap<_ , _> = self
			.pieces()
			.records( self.database() )?
			.into_iter()
			.filter( |( _ , one )| one.repo == repo )
			.map( |( id , one )| ( ( one.path.clone() , one.kind ) , ( id , one ) ) )
			.collect();
		for ( place , reason ) in folders_of( snapshot ) {
			let ( path , kind ) = &place;
			let name = format!( "{repo}/{path}" );
			let ( id , record ) = known.get( &place ).map( |( id , one )| ( *id , one ) ).unzip();
			let live = id.and_then( |id| self.pieces().by_id( id ) );
			let is_live = |version: Uuid| {
				live.as_ref()
					.is_some_and( |live| live.version == version && self.has_image( live ) )
			};
			let mut target = Target {
				repo: repo.to_owned() ,
				name: name.clone() ,
				id ,
				piece: None ,
				lists: live.as_ref().map( |live| live.lambdas.clone() ).unwrap_or_default() ,
				problem: None ,
				note: None ,
			};
			if let ( Some( live ) , true ) = ( &live , record.is_some_and( |record| record.stays ) ) {
				if is_live( live.version ) {
					let note = format!( "it stays on {}" , short( &live.commit ) );
					self.settle( work , &target , live.version , ( State::Held , Some( note ) ) )?;
				} else {
					target.piece = Some( Arc::clone( live ) );
					targets.push( target );
				}
				continue;
			}
			let found = match reason {
				Some( reason ) => Err( reason.to_owned() ) ,
				None => gather( snapshots , repo , path , *kind ).map_err( |why| why.to_string() ) ,
			};
			let found = match found {
				Ok( package ) if is_live( package.version ) => {
					if work
						.releases
						.get( repo )
						.is_some_and( |release| release.part( &name ).is_some() )
					{
						let note = work.releases[ repo ].part( &name ).and_then( |part| {
							part.reason.clone().filter( |_| part.state == State::Live )
						} );
						self.settle( work , &target , package.version , ( State::Live , note ) )?;
					}
					continue;
				}
				Ok( package ) => {
					let place = ( repo , &path[ .. ] , *kind );
					let ( piece , warnings ) = self.pieces().keep(
						self.database() ,
						place ,
						&snapshot.commit ,
						&package ,
					)?;
					target.id = Some( piece.id );
					target.note = ( !warnings.is_empty() ).then( || warnings.join( "; " ) );
					match piece.pin.clone() {
						Some( pin ) => {
							target.note = Some( format!( "it is pinned to {}" , short( &pin ) ) );
							self.pinned( work , snapshots , place , &pin )?
						}
						None => Ok( piece ) ,
					}
				}
				Err( problem ) => Err( problem ) ,
			};
			match found {
				Ok( piece ) if is_live( piece.version ) => {
					let note = target.note.take();
					self.settle( work , &target , piece.version , ( State::Held , note ) )?;
					continue;
				}
				Ok( piece ) if self.pages_of( repo , &piece , targets ) > MOST_PAGES => {
					let most = MOST_PAGES / 1_000_000;
					target.problem = Some( format!(
						"the pages of its repo are larger than {most} MB together"
					) );
				}
				Ok( piece ) => {
					target.lists.clone_from( &piece.lambdas );
					target.piece = Some( Arc::new( piece ) );
				}
				Err( problem ) => target.problem = Some( problem ) ,
			}
			targets.push( target );
		}
		Ok( () )
	}

	/// How much memory the pages of a repo take with this one, in bytes.
	fn pages_of( &self , repo: &str , new: &Piece , targets: &[ Target ] ) -> usize {
		if new.kind != PieceKind::Page {
			return 0;
		}
		let mut all: BTreeMap<_ , _> =
			self.pieces().all().into_iter().map( |piece| ( piece.id , piece ) ).collect();
		all.extend( targets.iter().filter_map( |one| one.piece.clone() ).map( |one| ( one.id , one ) ) );
		all.remove( &new.id );
		let others = all.values().filter( |piece| piece.repo == repo ).map( |piece| &**piece );
		others.chain( [ new ] ).flat_map( |piece| piece.files.values() ).map( Bytes::len ).sum()
	}

	/// The version that a page or a lambda had in the commit that it wants to stay on.
	fn pinned(
		&self ,
		work: &Work ,
		snapshots: &Snapshots ,
		( repo , path , kind ): ( &str , &str , PieceKind ) ,
		pin: &str ,
	) -> Result<Result<Piece , String>> {
		let snapshot = match work.repos.at( repo , pin ) {
			Ok( snapshot ) => snapshot ,
			Err( error ) => return Ok( Err( format!( "its pin does not work: {error:#}" ) ) ) ,
		};
		let ( mut then , commit ) = ( snapshots.clone() , snapshot.commit.clone() );
		then.insert( repo.to_owned() , Arc::new( snapshot ) );
		match gather( &then , repo , path , kind ) {
			Ok( package ) => {
				let kept = self.pieces().keep(
					self.database() ,
					( repo , path , kind ) ,
					&commit ,
					&package ,
				)?;
				Ok( Ok( kept.0 ) )
			}
			Err( problem ) => Ok( Err( format!( "in the commit of its pin: {problem}" ) ) ) ,
		}
	}

	/// Whether nothing has to be built before it can run.
	pub( super ) fn has_image( &self , piece: &Piece ) -> bool {
		!piece.has_dockerfile
			|| piece.image.is_some_and( |image| self.host.runner.has_image( image ) )
	}

	/// Brings one set to life, or says why that does not work. It says no if there is something
	/// newer.
	fn release( &self , work: &mut Work , set: &mut [ &mut Target ] ) -> Result<bool> {
		let repos: BTreeSet<_> = set.iter().map( |target| target.repo.clone() ).collect();
		if self.is_newer( work , &repos ) {
			return Ok( false );
		}
		let number = Uuid::random();
		self.find_missing( set );
		let tried = self.tried( set );
		for target in set.iter_mut().filter( |target| target.problem.is_none() ) {
			let Some( piece ) = &target.piece else { continue };
			let version = self.pieces().version( self.database() , piece.id , piece.version )?;
			let failed = version.and_then( |version| version.failed );
			target.problem =
				failed.filter( |failed| failed.tried == tried ).map( |failed| failed.reason );
		}
		for target in set.iter_mut().filter( |target| target.problem.is_none() ) {
			self.show( work , target , number , State::Found )?;
		}
		let fail = |target: &mut Target , reason: String| {
			target.problem = Some( reason.clone() );
			let Some( piece ) = &target.piece else { return Ok( () ) };
			let failed = Some( ( piece.version , Failed { reason , tried } ) );
			self.pieces().set_failed( self.database() , piece.id , failed )
		};

		for target in set.iter_mut().filter( |target| target.problem.is_none() ) {
			let Some( piece ) = target.piece.clone().filter( |piece| !self.has_image( piece ) ) else {
				continue;
			};
			self.show( work , target , number , State::Building )?;
			let is_fresh = work.wanted == Some( ( piece.id , true ) );
			match self.build( work , &piece , is_fresh ) {
				// Whatever went wrong is the fault of the stop.
				_ if self.is_stopped() => return Ok( false ) ,
				Ok( image ) => {
					self.pieces().set_image( self.database() , &piece , image )?;
					target.piece =
						Some( Arc::new( Piece { image: Some( image ) , ..Piece::clone( &piece ) } ) );
				}
				Err( reason ) => fail( target , reason )? ,
			}
			if self.is_newer( work , &repos ) {
				return Ok( false );
			}
		}

		if set.iter().all( |target| target.problem.is_none() ) {
			let new: Vec<_> = set.iter().filter_map( |target| target.piece.clone() ).collect();
			self.prepare( &new )?;
			for target in set.iter_mut() {
				let Some( piece ) =
					target.piece.clone().filter( |one| one.kind == PieceKind::Lambda )
				else {
					continue;
				};
				self.show( work , target , number , State::Checking )?;
				let checked = self.check( &piece , &new )?;
				if self.is_stopped() {
					return Ok( false );
				}
				match checked {
					Ok( None ) => {}
					Ok( Some( note ) ) => target.note = Some( add( target.note.take() , &note ) ) ,
					Err( reason ) => fail( target , reason )? ,
				}
				if self.is_newer( work , &repos ) {
					return Ok( false );
				}
			}
			if set.iter().all( |target| target.problem.is_none() ) {
				self.warn_of_held( set )?;
				self.go_live( &new )?;
				for target in set.iter() {
					self.show( work , target , number , State::Live )?;
				}
				return Ok( true );
			}
		}
		let names: Vec<_> =
			set.iter().filter( |one| one.problem.is_some() ).map( |one| one.name.clone() ).collect();
		for target in set.iter_mut() {
			let state = if target.problem.is_some() { State::Failed } else { State::Waiting };
			if state == State::Waiting {
				target.note = Some( format!( "it waits for {}" , names.join( ", " ) ) );
			}
			self.show( work , target , number , state )?;
		}
		Ok( true )
	}

	/// A page that lists a lambda which is not there would only fail once someone uses it.
	fn find_missing( &self , set: &mut [ &mut Target ] ) {
		let known: Vec<_> = set.iter().map( |one| ( one.name.clone() , one.id ) ).collect();
		for target in set.iter_mut().filter( |target| target.problem.is_none() ) {
			let Some( piece ) = &target.piece else { continue };
			let missing = piece.lambdas.iter().find_map( |name| {
				let id = self.pieces().id_of( name );
				let is_new =
					known.iter().any( |( one , its )| one == name || ( id.is_some() && *its == id ) );
				if is_new { None } else { self.pieces().find( name , PieceKind::Lambda ).err() }
			} );
			let Some( missing ) = missing else { continue };
			if piece.kind == PieceKind::Page {
				target.problem =
					Some( format!( "it lists a lambda that it cannot call: {missing}" ) );
			} else {
				let note = format!( "it lists a lambda that it cannot call: {missing}" );
				target.note = Some( add( target.note.take() , &note ) );
			}
		}
	}

	/// Stands for everything that decides how a try ends, as far as the host knows.
	fn tried( &self , set: &[ &mut Target ] ) -> Uuid {
		let mut lines = BTreeSet::new();
		for target in set {
			let version = target.piece.as_ref().map( |piece| piece.version );
			lines.insert( format!( "{} {version:?} {:?}" , target.name , target.problem ) );
			for name in &target.lists {
				let id = self.pieces().id_of( name );
				if !set.iter().any( |one| one.is_called( name , id ) ) {
					let live = self.pieces().find( name , PieceKind::Lambda ).ok();
					lines.insert( format!( "{name} {:?}" , live.map( |live| live.stamp() ) ) );
				}
			}
		}
		code_hash( lines.into_iter().collect::<Vec<_>>().join( "\n" ).as_bytes() )
	}

	/// One that stays back can be too old for what calls it.
	fn warn_of_held( &self , set: &mut [ &mut Target ] ) -> Result<()> {
		let held: HashMap<_ , _> = self
			.pieces()
			.records( self.database() )?
			.into_iter()
			.filter( |( _ , record )| record.stays )
			.collect();
		for target in set {
			let ids = target.lists.iter().filter_map( |name| self.pieces().id_of( name ) );
			let names: Vec<_> = ids.filter_map( |id| held.get( &id ) ).map( Record::folder ).collect();
			if !names.is_empty() {
				let note =
					format!( "it calls {}, which stays on an older version" , names.join( ", " ) );
				target.note = Some( add( target.note.take() , &note ) );
			}
		}
		Ok( () )
	}

	/// Everything in the host changes to the new versions at the same moment.
	pub( super ) fn go_live( &self , new: &[ Arc<Piece> ] ) -> Result<()> {
		self.host.apps.prepare( &Trial::new( new ) )?;
		for page in new.iter().filter( |piece| piece.kind == PieceKind::Page ) {
			self.host.files.add( page )?;
		}
		self.pieces().go_live( self.database() , new )?;
		self.publish()
	}

	/// Shows how far a target is.
	fn show( &self , work: &mut Work , target: &Target , set: Uuid , state: State ) -> Result<()> {
		let reason = target.problem.clone().or_else( || {
			let is_over = matches!( state , State::Live | State::Waiting );
			target.note.clone().filter( |_| is_over )
		} );
		let part = Part {
			name: target.name.clone() ,
			id: target.id ,
			version: target.piece.as_ref().map( |piece| piece.version ) ,
			state ,
			reason ,
			set: Some( set ) ,
		};
		self.put_part( work , &target.repo , part )
	}

	/// Shows one with which nothing has to be done.
	fn settle(
		&self ,
		work: &mut Work ,
		target: &Target ,
		version: Uuid ,
		( state , reason ): ( State , Option<String> ) ,
	) -> Result<()> {
		let set =
			work.releases.get( &target.repo ).and_then( |release| release.part( &target.name )?.set );
		let ( name , id ) = ( target.name.clone() , target.id );
		self.put_part(
			work ,
			&target.repo ,
			Part { name , id , version: Some( version ) , state , reason , set } ,
		)
	}

	pub( super ) fn put_part( &self , work: &mut Work , repo: &str , part: Part ) -> Result<()> {
		let is_live = part.id.is_some_and( |id| self.pieces().by_id( id ).is_some() );
		let why =
			part.reason.clone().unwrap_or_else( || format!( "it is {} now" , part.state.as_str() ) );
		self.pieces().set_problem( &part.name , ( !is_live ).then_some( why ) );
		let Some( release ) = work.releases.get_mut( repo ) else { return Ok( () ) };
		let is_same = |one: &Part| {
			// The number of a set is a new one each time.
			( one.state , &one.reason , one.version ) == ( part.state , &part.reason , part.version )
		};
		if release.part( &part.name ).is_some_and( is_same ) {
			return Ok( () );
		}
		let ( name , state ) = ( &part.name , part.state.as_str() );
		match ( &part.reason , part.state ) {
			( _ , State::Found | State::Building | State::Checking ) => {}
			( Some( reason ) , _ ) => log!( "[releases] {name} is {state}: {reason}" ) ,
			( None , _ ) => log!( "[releases] {name} is {state}" ) ,
		}
		release.set( part );
		release.ended = None;
		self.database().update( |tx| record::put( tx , repo , release ) )
	}
}

/// The pages and lambdas of a repo, with why one cannot be used.
fn folders_of( snapshot: &Snapshot ) -> BTreeMap<( String , PieceKind ) , Option<&'static str>> {
	let mut all = BTreeMap::new();
	for kind in PieceKind::ALL {
		for ( name , reason ) in snapshot.folders( kind.parent() ) {
			all.insert( ( format!( "{}/{name}" , kind.parent() ) , kind ) , reason );
		}
	}
	all
}

/// Groups those that call one another, by their places in the list.
fn sets( targets: &[ Target ] , id_of: impl Fn( &str ) -> Option<Uuid> ) -> Vec<Vec<usize>> {
	let mut group: Vec<usize> = ( 0..targets.len() ).collect();
	for ( at , target ) in targets.iter().enumerate() {
		for name in &target.lists {
			let id = id_of( name );
			for other in 0..targets.len() {
				if targets[ other ].is_called( name , id ) {
					let ( keep , change ) = ( group[ at ] , group[ other ] );
					group.iter_mut().filter( |one| **one == change ).for_each( |one| *one = keep );
				}
			}
		}
	}
	let mut sets: BTreeMap<usize , Vec<usize>> = BTreeMap::new();
	for ( at , group ) in group.into_iter().enumerate() {
		sets.entry( group ).or_default().push( at );
	}
	sets.into_values().collect()
}

fn pick<'a>( targets: &'a mut [ Target ] , places: &[ usize ] ) -> Vec<&'a mut Target> {
	let chosen = targets.iter_mut().enumerate().filter( |( at , _ )| places.contains( at ) );
	chosen.map( |( _ , target )| target ).collect()
}

fn add( note: Option<String> , more: &str ) -> String {
	note.map_or_else( || more.to_owned() , |note| format!( "{note}; {more}" ) )
}

/// The start of a commit, as Git shows it. The state of a folder has a long name of its own.
pub( super ) fn short( commit: &str ) -> &str {
	if commit.starts_with( "folder-" ) {
		"an earlier state of its folder"
	} else {
		commit.get( ..10 ).unwrap_or( commit )
	}
}
