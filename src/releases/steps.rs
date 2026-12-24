//! The single steps of a release, and what the owner can do by hand.

use std::sync::Arc;

use anyhow::Result;

use super::build::Report;
use super::engine::{ Engine , Order , Work };
use super::record::{ self , Part , State };
use super::round::short;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::pieces::records::versions;
use crate::pieces::{ Piece , PieceKind , Trial , gather };

/// An answer with what is wrong, for the owner.
fn problem( text: impl Into<String> ) -> Json {
	Json::object( [ ( "problem" , text.into().into() ) ] )
}

/// What a build says about its end by itself, so that nobody has to look for it in the log.
fn last_error( report: &Report ) -> String {
	let own = report.log.lines().rev().find_map( |line| line.strip_prefix( "error: " ) );
	let refused = report.refused.last().map( String::as_str );
	let said = refused.or( own ).map( |said| said.chars().take( 300 ).collect::<String>() );
	said.map( |said| format!( ". It said: {said}" ) ).unwrap_or_default()
}

impl Engine {
	/// Builds the image of a lambda and keeps what the build says.
	pub( super ) fn build(
		&self ,
		work: &mut Work ,
		lambda: &Piece ,
		is_fresh: bool ,
	) -> Result<Uuid , String> {
		let report = self.builder.build( lambda , is_fresh );
		let text = report.log.lines().chain( report.refused.iter().map( String::as_str ) );
		self.host.logs.build_says( &self.tester.instance , lambda , text );
		let result = report.image.ok_or_else( || {
			let problem = report.problem.as_deref().unwrap_or( "no reason was given" );
			format!( "its image is not built: {problem}{}" , last_error( &report ) )
		} );
		if work.wanted.is_some_and( |( id , _ )| id == lambda.id ) {
			work.report = Some( report );
		}
		result
	}

	/// Gets everything ready that a check of these needs.
	pub( super ) fn prepare( &self , new: &[ Arc<Piece> ] ) -> Result<()> {
		let instance = &self.tester.instance;
		for name in new.iter().flat_map( |piece| piece.collections.keys() ) {
			if instance.collections.find( name ).is_none() {
				let name = Json::from( name.as_str() );
				let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
				instance.collections.add( &text , &instance.database )?;
			}
		}
		self.keep( new )
	}

	/// Checks a lambda in the test instance, where nothing of that is left afterwards. The inner
	/// error is for the owner.
	pub( super ) fn check(
		&self ,
		lambda: &Arc<Piece> ,
		set: &[ Arc<Piece> ] ,
	) -> Result<Result<Option<String> , String>> {
		let instance = &self.tester.instance;
		instance.database.remember()?;
		let checked = self.host.lambdas.check( lambda , &Arc::new( Trial::new( set ) ) , &self.tester );
		instance.database.undo()?;
		self.host.docs.forget( instance );
		self.host.attached.sweep( instance )?;
		Ok( checked )
	}

	/// Builds the image of a live version again. If that or its check fails, the image from before
	/// stays.
	pub( super ) fn rebuild(
		&self ,
		work: &mut Work ,
		live: &Arc<Piece> ,
		is_fresh: bool ,
	) -> Result<Option<String>> {
		let image = match self.build( work , live , is_fresh ) {
			Ok( image ) => image ,
			Err( problem ) => return self.not_rebuilt( work , live , problem ) ,
		};
		let new = [ Arc::new( Piece { image: Some( image ) , ..Piece::clone( live ) } ) ];
		self.prepare( &new )?;
		let checked = self.check( &new[ 0 ] , &new )?;
		if self.is_stopped() {
			return Ok( Some( "the host stops".to_owned() ) );
		}
		if let Err( problem ) = checked {
			self.keep( &[] )?;
			return self.not_rebuilt( work , live , problem );
		}
		self.go_live( &new )?;
		log!( "[releases] {} is live with a new image" , live.name );
		Ok( None )
	}

	fn not_rebuilt(
		&self ,
		work: &mut Work ,
		live: &Piece ,
		problem: String ,
	) -> Result<Option<String>> {
		let reason = format!( "it has its old image, because a new one cannot be used: {problem}" );
		log!( "[releases] {}: {reason}" , live.name );
		self.put_state( work , live , State::Live , Some( reason ) )?;
		Ok( Some( problem ) )
	}

	fn put_state(
		&self ,
		work: &mut Work ,
		piece: &Piece ,
		state: State ,
		reason: Option<String> ,
	) -> Result<()> {
		let records = self.pieces().records( self.database() )?;
		let Some( ( _ , record ) ) = records.iter().find( |( id , _ )| *id == piece.id ) else {
			return Ok( () );
		};
		let ( name , version ) = ( record.folder() , Some( piece.version ) );
		self.put_part(
			work ,
			&piece.repo ,
			Part { name , id: Some( piece.id ) , version , state , reason , set: None } ,
		)
	}

	/// Does what the owner asked for. What is wrong is in the answer.
	pub( super ) fn obey( &self , work: &mut Work , order: &Order ) -> Result<Json> {
		let ( Order::Build { name , .. } | Order::GoBack { name , .. } | Order::Follow { name } ) =
			order;
		let Some( id ) = self.pieces().id_of( name ) else {
			return Ok( problem( format!( "there is no {name}" ) ) );
		};
		match order {
			Order::Build { is_fresh , .. } => self.build_now( work , id , *is_fresh ) ,
			Order::GoBack { commit , .. } => self.go_back( work , id , commit.as_deref() ) ,
			Order::Follow { .. } => {
				self.pieces().set_stays( self.database() , id , false )?;
				// The next round does the rest.
				work.is_due = true;
				Ok( Json::object( [] ) )
			}
		}
	}

	/// Tries again what has failed, or builds the image of what is live once more.
	fn build_now( &self , work: &mut Work , id: Uuid , is_fresh: bool ) -> Result<Json> {
		self.pieces().set_failed( self.database() , id , None )?;
		( work.wanted , work.report ) = ( Some( ( id , is_fresh ) ) , None );
		let is_done = self.round( work );
		let answer = self.built( work , id , is_fresh );
		( work.wanted , work.is_due ) = ( None , !is_done? );
		Ok( answer?.into() )
	}

	fn built( &self , work: &mut Work , id: Uuid , is_fresh: bool ) -> Result<Report> {
		let live = self.pieces().by_id( id );
		let mut problem = None;
		if work.report.is_none()
			&& let Some( live ) = live.filter( |live| live.has_dockerfile )
		{
			problem = self.rebuild( work , &live , is_fresh )?;
		}
		let failed = work.releases.values().flat_map( |release| &release.parts ).find_map( |part| {
			let is_it =
				part.id == Some( id ) && matches!( part.state , State::Failed | State::Waiting );
			part.reason.clone().filter( |_| is_it )
		} );
		let nothing = || Report {
			problem: Some( "it has no Dockerfile, so there is nothing to build".to_owned() ) ,
			..Report::default()
		};
		let mut report = work.report.take().unwrap_or_else( nothing );
		report.problem = problem.or( failed ).or( report.problem );
		Ok( report )
	}

	/// Makes an earlier version live, and has it stay there.
	fn go_back( &self , work: &mut Work , id: Uuid , commit: Option<&str> ) -> Result<Json> {
		let records = self.pieces().records( self.database() )?;
		let Some( ( _ , record ) ) = records.into_iter().find( |( one , _ )| *one == id ) else {
			return Ok( problem( "it is not there any more" ) );
		};
		let version = match commit {
			None => {
				record.previous.ok_or_else( || "there is no version before this one".to_owned() )
			}
			Some( commit ) => {
				self.version_of( work , id , &record.repo , &record.path , record.kind , commit )?
			}
		};
		let version = match version {
			Ok( version ) => version ,
			Err( reason ) => return Ok( problem( reason ) ) ,
		};
		let mut piece = match self.pieces().load( self.database() , id , version ) {
			Ok( piece ) => piece ,
			Err( error ) => return Ok( problem( format!( "it cannot go back: {error:#}" ) ) ) ,
		};
		if !self.has_image( &piece ) {
			let image = match self.build( work , &piece , false ) {
				Ok( image ) => image ,
				Err( reason ) => return Ok( problem( reason ) ) ,
			};
			piece.image = Some( image );
			let new = [ Arc::new( piece.clone() ) ];
			self.prepare( &new )?;
			if let Err( reason ) = self.check( &new[ 0 ] , &new )? {
				return Ok( problem( reason ) );
			}
		}
		let others = self.others( id , &record.repo , record.live )?;
		let piece = Arc::new( piece );
		// It comes first. Otherwise a stop in between would bring the new version back.
		self.pieces().set_stays( self.database() , id , true )?;
		self.go_live( &[ Arc::clone( &piece ) ] )?;
		let note = format!( "it stays on {}" , short( &piece.commit ) );
		self.put_state( work , &piece , State::Held , Some( note ) )?;
		work.is_due = true;
		Ok( Json::object( [ ( "commit" , short( &piece.commit ).into() ) , ( "others" , others.into() ) ] ) )
	}

	/// The version that a page or a lambda had in a commit.
	fn version_of(
		&self ,
		work: &Work ,
		id: Uuid ,
		repo: &str ,
		path: &str ,
		kind: PieceKind ,
		commit: &str ,
	) -> Result<Result<Uuid , String>> {
		let kept = self.database().view( |tx| versions( tx , id ) )?;
		if commit.len() >= 7
			&& let Some( ( version , _ ) ) =
				kept.iter().find( |( _ , one )| one.commit.starts_with( commit ) )
		{
			return Ok( Ok( *version ) );
		}
		let snapshot = match work.repos.at( repo , commit ) {
			Ok( snapshot ) => snapshot ,
			Err( error ) => return Ok( Err( format!( "{error:#}" ) ) ) ,
		};
		let ( mut then , commit ) = ( work.repos.snapshots() , snapshot.commit.clone() );
		then.insert( repo.to_owned() , Arc::new( snapshot ) );
		match gather( &then , repo , path , kind ) {
			Err( reason ) => Ok( Err( format!( "in that commit: {reason}" ) ) ) ,
			Ok( package ) => {
				self.pieces().keep( self.database() , ( repo , path , kind ) , &commit , &package )?;
				Ok( Ok( package.version ) )
			}
		}
	}

	/// What went live together with a version.
	fn others( &self , id: Uuid , repo: &str , live: Option<Uuid> ) -> Result<Vec<String>> {
		let releases = self.database().view( |tx| record::all( tx , repo ) )?;
		for release in releases.iter().rev() {
			let own = release.parts.iter().find( |part| {
				part.id == Some( id ) && part.version == live && part.state == State::Live
			} );
			if let Some( set ) = own.and_then( |own| own.set ) {
				let same = release
					.parts
					.iter()
					.filter( |part| part.set == Some( set ) && part.id != Some( id ) );
				return Ok( same.map( |part| part.name.clone() ).collect() );
			}
		}
		Ok( Vec::new() )
	}
}
