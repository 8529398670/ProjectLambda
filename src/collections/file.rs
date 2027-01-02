//! A collection's own `config.yaml`.

use std::time::Duration;

use super::{ ARE_WRITTEN , Clash , Encryption , Keep , Offline , SeenBy , Sharing };
use crate::config::reader::{ Reader , Section };
use crate::config::units::{ DAY , SECOND };
use crate::docs::paths::Path;
use crate::indexes::Fields;
use crate::lists::text::Can;
use crate::names;
use crate::yaml::{ self , Problem };

/// How many lambdas can write one collection.
const MOST_WRITERS: usize = 50;

/// How many fields can be indexed.
const MOST_INDEXES: usize = 20;

/// What the file says.
#[ derive( Debug ) ]
pub( super ) struct Settings {
	pub name: String ,
	pub indexes: Fields ,
	pub encryption: Encryption ,
	pub sharing: Sharing ,
	pub keep: Keep ,
	pub offline: Offline ,
	pub clash: Clash ,
	/// The full names of the only lambdas that can change docs there.
	pub written_by: Option<Vec<String>> ,
	/// How much such a collection can store, in bytes.
	pub storage: Option<u64> ,
}

/// The longest that something can be kept.
const LONGEST: Duration = Duration::from_secs( 100 * 365 * 24 * 60 * 60 );

/// Reads the file, and gives the warnings about it too.
///
/// A setting this host does not have yet is a mistake and not a warning. Whoever
/// wrote it counts on it. What was saved before is read, also if it is not.
///
/// # Errors
///
/// With everything that is wrong in the file.
pub( super ) fn parse( text: &str , is_saved: bool ) -> Result<( Settings , Vec<Problem> ) , Vec<Problem>> {
	let node = yaml::parse( text ).map_err( |problem| vec![ problem ] )?;
	let reader = Reader::default();
	let top = reader.open( "" , Some( &node ) );
	let new_docs = top.child( "new_docs" );
	if !ARE_WRITTEN && !is_saved && top.has( "written_by" ) {
		top.wrong( "written_by" , "is not supported yet" );
	}
	let written_by = read_writers( &top );
	let is_written = written_by.is_some();
	let storage = top.has( "storage" ).then( || {
		if !is_written {
			top.wrong( "storage" , "needs a written_by" );
		}
		top.size( "storage" , 0 , 1 , u64::MAX )
	});

	let name = top.text( "name" , "" );
	if !names::is_plain( &name ) {
		top.wrong( "name" , "must be a name with only lowercase letters, digits, - and _" );
	}
	let encryption = match new_docs.text( "encryption" , "end-to-end" ).as_str() {
		"host-readable" => Encryption::HostReadable ,
		"end-to-end" => Encryption::EndToEnd ,
		other => {
			let help = format!( "must be end-to-end or host-readable, not {other:?}" );
			new_docs.wrong( "encryption" , &help );
			Encryption::EndToEnd
		}
	};
	// The host keeps the rule of who writes there, so it has to be able to read the docs.
	let encryption = if is_written { Encryption::HostReadable } else { encryption };
	if is_written && new_docs.has( "encryption" ) && new_docs.text( "encryption" , "" ) == "end-to-end"
	{
		new_docs.wrong( "encryption" , "must be host-readable with written_by" );
	}
	let sharing = read_sharing( &top , &new_docs , is_written );
	new_docs.finish();
	let indexes = top.child( "indexes" );
	let fields =
		Fields { filter: read_fields( &indexes , "filter" ) , text: read_fields( &indexes , "text" ) };
	if fields.filter.len() + fields.text.len() > MOST_INDEXES {
		top.wrong( "indexes" , &format!( "can have {MOST_INDEXES} fields at most" ) );
	}
	indexes.finish();
	let keep = read_keep( &top );
	// Docs that nobody needs for long are not worth a place on every device.
	let usual = if keep.is_throwaway { Offline::Off } else { Offline::Edit };
	let offline = Offline::read( &top , "offline" , usual );
	// Only the lambda knows its rules, and it does not run on a device.
	let offline = if is_written { offline.min( Offline::Read ) } else { offline };
	let clash = match top.text( "clash" , "ask" ).as_str() {
		"ask" => Clash::Ask ,
		"last" => Clash::Last ,
		"first" => Clash::First ,
		other => {
			top.wrong( "clash" , &format!( "must be ask, last or first, not {other:?}" ) );
			Clash::Ask
		}
	};
	top.finish();
	let ( warnings , problems ) = reader.finish();
	if problems.is_empty() {
		Ok( (
			Settings {
				name ,
				indexes: fields ,
				encryption ,
				sharing ,
				keep ,
				offline ,
				clash ,
				written_by ,
				storage ,
			} ,
			warnings ,
		))
	} else {
		Err( problems )
	}
}

/// Reads the names of the lambdas that alone can change docs.
fn read_writers( top: &Section ) -> Option<Vec<String>> {
	let listed = top.list( "written_by" )?;
	let mut names = Vec::new();
	for ( name , line ) in listed {
		let wrong = |message| top.reader().add( Problem { line , message } );
		let parts: Vec<_> = name.split( '/' ).collect();
		let is_full = matches!( parts[ .. ] , [ repo , "lambdas" , own ] if names::is_plain( repo ) && names::is_plain( own ) );
		if !is_full {
			wrong( format!(
				"written_by needs full names, such as tools/lambdas/play, not {name:?}"
			));
		} else if names.contains( &name ) {
			wrong( format!( "written_by has {name} twice" ) );
		} else {
			names.push( name );
		}
	}
	if names.len() > MOST_WRITERS {
		top.wrong( "written_by" , &format!( "can have {MOST_WRITERS} lambdas at most" ) );
	}
	Some( names )
}

/// Reads who sees new docs, and who can add some.
fn read_sharing( top: &Section , new_docs: &Section , is_written: bool ) -> Sharing {
	let seen_by = match new_docs.text( "seen_by" , "maker" ).as_str() {
		"maker" => SeenBy::Maker ,
		"group" => SeenBy::Group ,
		"everyone" => SeenBy::Everyone ,
		"nobody" if is_written => SeenBy::Nobody ,
		"nobody" => {
			new_docs.wrong( "seen_by" , "can be nobody only with written_by" );
			SeenBy::Nobody
		}
		other => {
			let help = format!( "must be maker, group or everyone, not {other:?}" );
			new_docs.wrong( "seen_by" , &help );
			SeenBy::Maker
		}
	};
	let others_can = new_docs.has( "others_can" ).then( || new_docs.text( "others_can" , "" ) );
	let others_can = others_can.and_then( |word| {
		let can = Can::read( &word );
		if can.is_none() {
			new_docs.wrong( "others_can" , "must be read, add or change" );
		}
		can
	});
	let group = new_docs.has( "group" ).then( || new_docs.text( "group" , "" ) );
	if group.is_some() && seen_by != SeenBy::Group {
		new_docs.wrong( "group" , "needs seen_by: group" );
	}
	if is_written {
		for ( section , key ) in [ ( new_docs , "others_can" ) , ( top , "can_add" ) ] {
			if section.has( key ) {
				section.warn( key , "is not used with written_by" );
			}
		}
	}
	let can_add = top.list( "can_add" );
	let can_add = can_add.map( |all| all.into_iter().map( |( name , _ )| name ).collect() );
	let ( others_can , can_add ) = if is_written { ( None , None ) } else { ( others_can , can_add ) };
	Sharing { seen_by , others_can , group , can_add }
}

/// Reads how long what is not there any more can come back.
fn read_keep( top: &Section ) -> Keep {
	let usual = Keep::default();
	let copies = top.child( "keep_copies" );
	let time =
		|section: &Section , key , usual| section.duration( key , usual , Duration::ZERO , LONGEST );
	let delete_after = match top.text( "delete_after" , "0" ).as_str() {
		"0" => None ,
		_ => Some( top.duration( "delete_after" , DAY , SECOND , LONGEST ) ) ,
	};
	let keep = Keep {
		join_saves: top.duration( "join_saves" , usual.join_saves , Duration::ZERO , DAY ) ,
		all_copies: time( &copies , "all" , usual.all_copies ) ,
		daily_copies: time( &copies , "daily" , usual.daily_copies ) ,
		undo: time( top , "keep_undo" , usual.undo ) ,
		trash: time( top , "keep_trash" , usual.trash ) ,
		delete_after ,
		is_throwaway: top.flag( "throwaway" , false ) ,
		name_field: top.has( "name_field" ).then( || top.text( "name_field" , "" ) ).and_then( |text| {
			Path::parse( &text ).map_err( |problem| top.wrong( "name_field" , &problem ) ).ok()
		}) ,
	};
	copies.finish();
	if keep.is_throwaway && keep.delete_after.is_none() {
		top.wrong( "throwaway" , "needs a delete_after" );
	}
	keep
}

fn read_fields( indexes: &Section , key: &str ) -> Vec<Path> {
	let mut fields = Vec::new();
	for ( text , line ) in indexes.list( key ).unwrap_or_default() {
		let wrong = |message| indexes.reader().add( Problem { line , message } );
		match Path::parse( &text ) {
			Ok( field ) if fields.contains( &field ) => {
				wrong( format!( "indexes.{key} has {text} twice" ) );
			}
			Ok( field ) => fields.push( field ) ,
			Err( problem ) => wrong( problem ) ,
		}
	}
	fields
}

#[ cfg( test ) ]
mod tests {
	use super::{ super::SeenBy , * };

	fn parse( text: &str ) -> Result<( Settings , Vec<Problem> ) , Vec<Problem>> {
		super::parse( text , false )
	}

	#[ test ]
	fn what_only_lambdas_write() {
		let text = "name: hands\nwritten_by: [games/lambdas/rook, a/lambdas/b]\nstorage: 2MB\nnew_docs: {seen_by: nobody}\noffline: edit";
		let ( settings , warnings ) = parse( text ).unwrap();
		assert_eq!( warnings , [] );
		let names = vec![ "games/lambdas/rook".to_owned() , "a/lambdas/b".to_owned() ];
		assert_eq!( settings.written_by , Some( names ) );
		assert!( settings.storage.is_some_and( |bytes| bytes >= 2_000_000 ) );
		assert_eq!( settings.encryption , Encryption::HostReadable );
		assert_eq!( settings.sharing.seen_by , SeenBy::Nobody );
		assert_eq!( settings.offline , Offline::Read );
		// A list with nothing on it means that nothing can write there.
		let ( settings , _ ) = parse( "name: a\nwritten_by: []\noffline: off" ).unwrap();
		assert_eq!( ( settings.written_by , settings.offline ) , ( Some( vec![] ) , Offline::Off ) );
		let ( settings , warnings ) =
			parse( "name: a\nwritten_by: []\ncan_add: [admin]\nnew_docs: {others_can: add}" )
				.unwrap();
		assert_eq!( ( settings.sharing , warnings.len() ) , ( Sharing::default() , 2 ) );
	}

	#[ test ]
	fn good_files() {
		let ( settings , warnings ) =
			parse( "name: cards\nnew_docs: {encryption: host-readable}\n" ).unwrap();
		assert!( settings.indexes.is_empty() );
		assert_eq!( settings.encryption , Encryption::HostReadable );
		for text in [ "name: a" , "name: a\nnew_docs: {encryption: end-to-end}" ] {
			assert_eq!( parse( text ).unwrap().0.encryption , Encryption::EndToEnd );
		}
		assert_eq!( ( settings.name.as_str() , warnings.len() ) , ( "cards" , 0 ) );
		let ( _ , warnings ) = parse(
			"name: my-cards_2\nother: 1\nnew_docs:\n  encryption: host-readable\n  more: 1" ,
		)
		.unwrap();
		let mut lines: Vec<_> = warnings.iter().map( |warning| warning.line ).collect();
		lines.sort_unstable();
		assert_eq!( lines , [ 2 , 5 ] );
		let text = "name: a\nnew_docs: {encryption: host-readable}\nindexes:\n  filter: [due, /a/b]\n  text: [due]";
		let ( settings , warnings ) = parse( text ).unwrap();
		let shown = |fields: &[ Path ]| fields.iter().map( ToString::to_string ).collect::<Vec<_>>();
		assert_eq!( shown( &settings.indexes.filter ) , [ "/due" , "/a/b" ] );
		assert_eq!( ( shown( &settings.indexes.text ) , warnings.len() ) , ( vec![ "/due".to_owned() ] , 0 ) );
	}

	#[ test ]
	fn how_long_things_are_kept() {
		let keep = |text: &str| parse( &format!( "name: a\n{text}" ) ).unwrap().0.keep;
		assert_eq!( keep( "" ) , Keep::default() );
		assert_eq!( keep( "delete_after: 0" ).delete_after , None );
		let own = keep(
			"join_saves: 0s\nkeep_copies: {all: 1d, daily: 7d}\nkeep_undo: 2d\nkeep_trash: 3d\ndelete_after: 10m\nthrowaway: true\nname_field: a/b" ,
		);
		let want = Keep {
			join_saves: Duration::ZERO ,
			all_copies: DAY ,
			daily_copies: 7 * DAY ,
			undo: 2 * DAY ,
			trash: 3 * DAY ,
			delete_after: Some( Duration::from_secs( 600 ) ) ,
			is_throwaway: true ,
			name_field: Some( Path::parse( "a/b" ).unwrap() ) ,
		};
		assert_eq!( own , want );
	}

	#[ test ]
	fn what_waits_for_the_host() {
		let read = |text: &str| {
			let settings = parse( &format!( "name: a\n{text}" ) ).unwrap().0;
			( settings.offline , settings.clash )
		};
		assert_eq!( read( "" ) , ( Offline::Edit , Clash::Ask ) );
		assert_eq!( read( "offline: read\nclash: last" ) , ( Offline::Read , Clash::Last ) );
		assert_eq!( read( "offline: off\nclash: first" ) , ( Offline::Off , Clash::First ) );
		assert_eq!( read( "delete_after: 10m\nthrowaway: true" ).0 , Offline::Off );
		let own = "delete_after: 10m\nthrowaway: true\noffline: edit";
		assert_eq!( read( own ).0 , Offline::Edit );
	}

	#[ test ]
	fn every_mistake_names_its_line() {
		const GOOD: &str = "new_docs: {encryption: host-readable}\n";
		for ( text , line , says ) in [
			( GOOD.to_owned() , 0 , "name must be" ) ,
			( format!( "{GOOD}name: My Cards" ) , 2 , "name must be" ) ,
			( format!( "{GOOD}name: [a]" ) , 2 , "name must be" ) ,
			( "name: cards\nnew_docs: {encryption: none}".to_owned() , 2 , "not \"none\"" ) ,
			( format!( "{GOOD}name: cards\nwritten_by: [a]" ) , 3 , "needs full names" ) ,
			( "name: a\nwritten_by: [a/pages/b]".to_owned() , 2 , "needs full names" ) ,
			( "name: a\nwritten_by: [a/lambdas/b, a/lambdas/b]".to_owned() , 2 , "twice" ) ,
			( "name: a\nstorage: 1MB".to_owned() , 2 , "needs a written_by" ) ,
			(
				"name: a\nwritten_by: []\nnew_docs: {encryption: end-to-end}".to_owned() ,
				3 ,
				"must be host-readable" ,
			) ,
			( format!( "{GOOD}name: cards\nindexes: {{text: a}}" ) , 3 , "must be a list" ) ,
			( format!( "{GOOD}name: cards\nindexes: {{text: [a, /a]}}" ) , 3 , "twice" ) ,
			( format!( "{GOOD}name: cards\nindexes: {{filter: [/a~]}}" ) , 3 , "needs a 0 or 1" ) ,
			(
				format!(
					"{GOOD}name: cards\nindexes: {{filter: [{}]}}" ,
					( 0..21 ).map( |at| format!( "a{at}" ) ).collect::<Vec<_>>().join( "," )
				) ,
				3 ,
				"20 fields at most" ,
			) ,
			(
				"name: cards\nnew_docs:\n  encryption: host-readable\n  seen_by: nobody"
					.to_owned() ,
				4 ,
				"only with written_by" ,
			) ,
			( "name: a\nname: b".to_owned() , 2 , "twice" ) ,
			( "name: a\noffline: maybe".to_owned() , 2 , "must be edit, read or off" ) ,
			( "name: a\nclash: mine".to_owned() , 2 , "must be ask, last or first" ) ,
			( "- a".to_owned() , 1 , "keys and values" ) ,
			( "name: a\nthrowaway: true".to_owned() , 2 , "needs a delete_after" ) ,
			( "name: a\ndelete_after: 5".to_owned() , 2 , "must be a time" ) ,
			( "name: a\nkeep_copies: {all: often}".to_owned() , 2 , "must be a time" ) ,
			( "name: a\nname_field: /a~".to_owned() , 2 , "needs a 0 or 1" ) ,
		] {
			let problems = parse( &text ).unwrap_err();
			let found =
				problems.iter().any( |one| one.line == line && one.message.contains( says ) );
			assert!( found , "{text}: {problems:?}" );
		}
	}
}
