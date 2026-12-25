//! The pages and lambdas of an export that this host does not have. They become a repo that is a
//! plain folder, which goes live like any other. Its owner can give it a Git address later.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{ Path , PathBuf };
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };

use super::{ OfPiece , Stage };
use crate::config::edit::New;
use crate::pieces::{ Code , PieceKind , read_code };
use crate::releases::Engine;
use crate::store::private_folder;

/// How long the lambdas can take to be built and tested.
const PATIENCE: Duration = Duration::from_secs( 2 * 60 * 60 );
const LOOK_AGAIN: Duration = Duration::from_millis( 300 );

impl OfPiece {
	pub( super ) fn name( &self ) -> String {
		format!( "{}/{}" , self.repo , self.path )
	}
}

/// Whether a page or a lambda with this name is live here.
fn is_here( engine: &Engine , piece: &OfPiece ) -> bool {
	engine.host().apps.pieces().find( &piece.name() , piece.kind ).is_ok()
}

/// Those that are not live here, and why they cannot come from the export, if so.
pub( super ) fn missing<'a>(
	engine: &Engine ,
	folder: &Path ,
	pieces: &'a [ OfPiece ] ,
) -> ( Vec<&'a OfPiece> , Option<String> ) {
	let missing: Vec<_> = pieces.iter().filter( |piece| !is_here( engine , piece ) ).collect();
	let repos = engine.problems();
	// One that an import has made can get more.
	let taken = missing
		.iter()
		.find( |piece| repos.contains_key( &piece.repo ) && !folder.join( &piece.repo ).exists() );
	let problem = taken.map( |piece| {
		format!( "The repo {} is here, but {} is not live in it." , piece.repo , piece.path )
	} );
	( missing , problem )
}

/// Adds what is missing, and waits until it is live. The inner error says why it is not.
pub( super ) fn install( engine: &Engine , folder: &Path , stage: &Stage ) -> Result<Result<() , String>> {
	let ( missing , problem ) = missing( engine , folder , &stage.about.pieces );
	if let Some( problem ) = problem {
		return Ok( Err( problem ) );
	}
	if missing.is_empty() {
		return Ok( Ok( () ) );
	}
	let mut repos = BTreeSet::new();
	let mut files: BTreeMap<PathBuf , ( bool , Vec<u8> )> = BTreeMap::new();
	for piece in &missing {
		let packed = stage.package( piece.version )?;
		let code = Code::unpack( &packed )?;
		let shared = match read_code( piece.kind , &piece.repo , &code , &piece.defaults ) {
			Ok( read ) => read.declared.shared ,
			Err( problem ) => return Ok( Err( format!( "{}: {problem}" , piece.name() ) ) ) ,
		};
		repos.insert( piece.repo.clone() );
		if !piece.defaults.is_empty() {
			let own = Path::new( &piece.repo ).join( "config.yaml" );
			files.insert( own , ( false , piece.defaults.clone().into_bytes() ) );
		}
		for ( path , file ) in code.files {
			let mut place = Path::new( &piece.repo ).join( &piece.path ).join( &path );
			// A shared folder goes back to where it was shared from.
			if let Some( ( last , rest ) ) =
				path.strip_prefix( "shared/" ).and_then( |path| path.split_once( '/' ) )
				&& let Some( name ) = shared.get( last )
			{
				repos.extend( name.split( '/' ).next().map( str::to_owned ) );
				place = Path::new( name ).join( rest );
			}
			files.insert( place , ( file.runs , file.body.to_vec() ) );
		}
	}
	let known = engine.problems();
	for ( path , ( runs , body ) ) in &files {
		let is_plain =
			path.components().all( |part| matches!( part , std::path::Component::Normal( _ ) ) );
		anyhow::ensure!( is_plain , "a path in the code leads out of it" );
		let repo = path.iter().next().and_then( |name| name.to_str() ).unwrap_or_default();
		let to = folder.join( path );
		// A shared folder of a repo that is here is already there.
		if known.contains_key( repo ) && ( !folder.join( repo ).exists() || to.exists() ) {
			continue;
		}
		private_folder( to.parent().context( "it has no folder" )? )?;
		fs::write( &to , body )?;
		let mode = if *runs { 0o700 } else { 0o600 };
		fs::set_permissions( &to , fs::Permissions::from_mode( mode ) )?;
	}
	for repo in repos.iter().filter( |repo| !known.contains_key( *repo ) ) {
		let from = folder.join( repo ).to_str().context( "the path of the data folder" )?.to_owned();
		let new = New::Map( vec![ ( "folder".to_owned() , New::Text( from ) ) ] );
		if let Err( problem ) = engine.change_repos( &[ ( &[ "repos" , repo ] , Some( &new ) ) ] )? {
			return Ok( Err( problem ) );
		}
	}
	wait( engine , &missing )
}

fn wait( engine: &Engine , missing: &[ &OfPiece ] ) -> Result<Result<() , String>> {
	let ( asked , end ) = ( engine.ask() , Instant::now() + PATIENCE );
	while !engine.is_done( asked ) {
		if Instant::now() > end {
			return Ok( Err( "Its pages and lambdas took too long.".to_owned() ) );
		}
		sleep( LOOK_AGAIN );
	}
	let Some( piece ) = missing.iter().find( |piece| !is_here( engine , piece ) ) else {
		return Ok( Ok( () ) );
	};
	let kind = if piece.kind == PieceKind::Page { "page" } else { "lambda" };
	Ok( Err( format!( "The {kind} {} did not go live. The Releases screen says why." , piece.name() ) ) )
}
