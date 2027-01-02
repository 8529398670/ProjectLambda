//! Takes back what somebody did last in an app, and does it again. What the host can open it
//! does by itself. For the rest it gives the shell the notes, and checks what comes back.

use std::collections::{ HashMap , HashSet };
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;

use super::past::changes_since;
use super::permits::Permits;
use super::read::{ describe , size_of };
use super::sealed::{ Put , show_note };
use super::trash::last_state;
use super::weight::{ Weight , most_values };
use super::write::{ Noted , Who , Writer , answer };
use super::{
	Clock , Docs , Meta , check_right , doc_key , doc_place , knows , open_body , parse_body , read_data ,
	shares ,
};
use crate::actions::{
	self , About , Action , Change , Clash , Direction , Empty , FileChange , How , Kept , LambdaCall , Note ,
	Numbered , Origin , Outcome , Part , Recorder , Share , Subject , Taking ,
};
use crate::attached;
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::lists::Sight;
use crate::lists::text::Can;
use crate::people::Instance;
use crate::room::{ self , Held };
use crate::schedules::{ self , Changed };
use crate::store::{ DOC_META , Tx };
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach };

/// The changes of one doc or file, the last one first.
pub( super ) struct Group {
	pub collection: Uuid ,
	pub subject: Subject ,
	/// Each with the action that it is a part of.
	pub changes: Vec<( Uuid , Numbered )> ,
	/// What they say, in the same order. Those of a doc can be large, so they are read one by one.
	others: Vec<Kept> ,
	is_sealed: bool ,
	weight: Weight ,
	/// The memory for the changes.
	_held: Held ,
}

impl Group {
	/// Looks at what the changes say.
	pub fn read(
		tx: &Tx ,
		collection: Uuid ,
		subject: Subject ,
		changes: Vec<( Uuid , Numbered )> ,
	) -> Result<Self> {
		let ( mut weight , mut others , mut is_sealed ) = ( Weight::default() , Vec::new() , false );
		let _held = actions::hold_parts( changes.len() )?;
		let bytes = changes.iter().map( |( _ , one )| one.part.size ).sum();
		if let Some( weight ) = Weight::beyond( bytes ) {
			return Ok( Self { collection , subject , changes , others , is_sealed , weight , _held } );
		}
		for ( action , one ) in &changes {
			match actions::note( tx , *action , one.number )? {
				Kept::Open( note ) => weight.add( &note ) ,
				Kept::Sealed( _ ) => {
					is_sealed = true;
					weight.add_sealed( one.part.size );
				}
				other => others.push( other ) ,
			}
			// The rest makes no difference then.
			if weight.is_too_much( 0 , 0 ) {
				break;
			}
		}
		Ok( Self { collection , subject , changes , others , is_sealed , weight , _held } )
	}

	/// What a lambda did elsewhere, if it is about that.
	fn call( &self ) -> Option<( &Numbered , &LambdaCall )> {
		match ( self.changes.first() , self.others.first() ) {
			( Some( ( _ , one ) ) , Some( Kept::Call( done ) ) ) if done.share.is_none() => {
				Some( ( one , done ) )
			}
			_ => None ,
		}
	}

	/// What was shared, if it is about that.
	pub fn share( &self ) -> Option<&Share> {
		match self.others.first() {
			Some( Kept::Call( LambdaCall { share: Some( share ) , .. } ) ) => Some( share ) ,
			_ => None ,
		}
	}

	/// Takes back all changes of a doc that the host can open, with one of them in memory at a time.
	/// Only with `is_noted` does it say how that can be taken back itself.
	pub fn take_back(
		&self ,
		tx: &Tx ,
		was_there: bool ,
		data: &Object ,
		is_noted: bool ,
	) -> Result<Outcome> {
		// Whoever wants to know that holds all of them already.
		let _held = ( !is_noted ).then( || self.weight.hold( false ) ).transpose()?;
		let mut taking = Taking::new( was_there , data );
		if !is_noted {
			taking = taking.without_changes();
		}
		for ( action , one ) in &self.changes {
			let Kept::Open( note ) = actions::note( tx , *action , one.number )? else {
				return Err( Failure::end_to_end().into() );
			};
			for change in changes_since( one , &note , None )? {
				taking.take( &change );
			}
		}
		Ok( taking.end() )
	}

	/// Whether they are too many for the doc as it is, or as it was before the trash.
	fn is_too_much_now( &self , tx: &Tx , instance: &Instance , doc: Uuid ) -> Result<bool> {
		if self.weight.is_too_much( 0 , 0 ) {
			return Ok( true );
		}
		let place = doc_place( self.collection , doc );
		let Some( meta ) = tx.get::<Meta>( DOC_META , &place )? else { return Ok( false ) };
		if meta.gone.as_ref().is_some_and( |gone| gone.for_good ) {
			return Ok( false );
		}
		let ( meta , sealed ) = last_state( tx , self.collection , doc , &meta )?;
		// It is opened only if it can matter.
		let most = most_values( sealed.len() );
		if meta.sealed.is_some() || !self.weight.is_too_much( sealed.len() , most ) {
			return Ok( self.weight.is_too_much( sealed.len() , 0 ) );
		}
		let key = doc_key( instance , doc , &meta )?;
		let body = open_body( &key , doc , meta.revision , &sealed ).context( "the body of a doc" )?;
		let ( data , _held ) = parse_body( &body )?;
		Ok( self.weight.is_too_much( sealed.len() , count( &data ) ) )
	}

	pub fn weight( &self ) -> &Weight {
		&self.weight
	}

	/// All changes of a file.
	pub fn files( &self ) -> Vec<FileChange> {
		let read = |kept: &Kept| match kept {
			Kept::File( change ) => Some( change.clone() ) ,
			_ => None ,
		};
		self.others.iter().filter_map( read ).collect()
	}

	/// All changes of a schedule.
	fn schedules( &self ) -> Vec<&Changed> {
		let mut found = Vec::new();
		for kept in &self.others {
			if let Kept::Schedule( change ) = kept {
				found.push( &**change );
			}
		}
		found
	}

	pub fn is_sealed( &self ) -> bool {
		self.is_sealed
	}
}

pub( super ) fn count( data: &Object ) -> usize {
	data.values().map( Json::count ).sum()
}

/// What is taken back or done again.
struct Target {
	id: Uuid ,
	action: Action ,
	direction: Direction ,
}

/// A collection, what was changed in it, and the changes, each with its action.
type Outline = ( Uuid , Subject , Vec<( Uuid , Numbered )> );

/// What is left of the parts of an action, by what they changed.
fn outlines( tx: &Tx , standing: Uuid ) -> Result<Vec<Outline>> {
	let ( mut all , mut places ) = ( Vec::<Outline>::new() , HashMap::new() );
	let ( left , _held ) = actions::left( tx , standing )?;
	for one in left.into_iter().rev() {
		let ( collection , subject ) = ( one.part.collection , one.part.subject );
		let at = *places.entry( subject ).or_insert_with( || {
			all.push( ( collection , subject , Vec::new() ) );
			all.len() - 1
		});
		all[ at ].2.push( ( standing , one ) );
	}
	Ok( all )
}

fn groups( tx: &Tx , standing: Uuid ) -> Result<Vec<Group>> {
	let read = |( collection , subject , changes )| Group::read( tx , collection , subject , changes );
	outlines( tx , standing )?.into_iter().map( read ).collect()
}

/// The collection of a part, if this page can change it.
pub( super ) fn collection_of(
	reach: &Reach ,
	instance: &Instance ,
	id: Uuid ,
) -> Result<Arc<Collection> , Failure> {
	let found = instance.collections.all().into_iter().find( |one| one.id == id );
	let found = found.ok_or_else( Failure::cannot_undo )?;
	match reach.collections.get( &found.name ) {
		Some( Access::Write ) => Ok( found ) ,
		_ => Err( Failure::not_listed( &found.name ) ) ,
	}
}

impl Target {
	/// Finds what is next, and checks that it is what the page thinks.
	fn find(
		tx: &Tx ,
		reach: &Reach ,
		direction: Direction ,
		wanted: Option<Uuid> ,
		empty: &Empty ,
	) -> Result<Self> {
		let found = actions::next( tx , reach.account , reach.app , reach.key , direction , empty )?;
		let ( id , action ) = found.ok_or_else( Failure::nothing_to_undo )?;
		if wanted.is_some_and( |wanted| wanted != id ) {
			return Err( Failure::changed( None ).into() );
		}
		Ok( Self { id , action , direction } )
	}

	/// What the changes that take it back are a part of.
	fn origin( &self , call: &Call , reach: &Reach ) -> Origin {
		let group = self.action.taking.unwrap_or( call.action_id );
		let undoes = Some( ( self.id , self.direction ) );
		let own = Origin::of( call , reach );
		let about = About { part_of: Some( group ) , undoes , ..own.about };
		Origin { group , undoes , about , ..own }
	}
}

/// What a shell says about the action that a batch takes back.
pub( super ) struct Undoes {
	action: Uuid ,
	standing: Uuid ,
	direction: Direction ,
	/// Whether what someone changed since is left as it is.
	skip: bool ,
}

impl Undoes {
	pub fn read( input: &Input ) -> Result<Option<Self> , Failure> {
		let Some( value ) = input.value( "undoes" ) else { return Ok( None ) };
		let Json::Object( value ) = value else {
			return Err( Failure::bad_input( "undoes" , "undoes must be an object." ) );
		};
		let value = Input::from( value.clone() );
		Ok( Some( Self {
			action: read_uuid( &value , "action" )? ,
			standing: read_uuid( &value , "standing" )? ,
			direction: read_direction( &value )? ,
			skip: input.flag( "skip_clashes" )? ,
		}))
	}
}

/// One entry of such a batch.
pub( super ) enum Entry {
	Sealed( Box<Put> ) ,
	/// For the host to take back, or only to note that it was. A shell says that of a doc in
	/// which there was nothing to change.
	Own {
		subject: Uuid ,
		leave: bool ,
	} ,
}

impl Entry {
	pub fn read( input: &Input ) -> Result<Self , Failure> {
		Ok( Self::Own { subject: read_uuid( input , "uuid" )? , leave: input.flag( "leave" )? } )
	}
}

fn read_uuid( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a UUID in lowercase." ) );
	input.text( name )?.parse().map_err( wrong )
}

fn read_direction( input: &Input ) -> Result<Direction , Failure> {
	match input.text( "direction" )? {
		"undo" => Ok( Direction::Undo ) ,
		"redo" => Ok( Direction::Redo ) ,
		_ => Err( Failure::bad_input( "direction" , "direction must be undo or redo." ) ) ,
	}
}

pub( super ) fn show_direction( direction: Direction ) -> Json {
	if direction == Direction::Undo { "undo" } else { "redo" }.into()
}

/// What one run through the changes did.
#[ derive( Default ) ]
pub( super ) struct Done {
	pub changed: Vec<Json> ,
	pub clashes: Vec<Json> ,
	/// The docs that lambdas saved while they took back what others did elsewhere.
	by_calls: HashSet<Uuid> ,
}

impl Done {
	fn after_calls( tx: &Tx , target: &Target ) -> Result<Self> {
		let mut done = Self::default();
		let Some( by ) = target.action.taking else { return Ok( done ) };
		let mut has_calls = false;
		actions::each_part( tx , by , |one| {
			match one.part.subject {
				Subject::Call( _ ) => has_calls = true ,
				Subject::Doc( doc ) => drop( done.by_calls.insert( doc ) ) ,
				Subject::File( _ ) | Subject::Schedule( _ ) => {}
			}
			Ok( false )
		})?;
		if !has_calls {
			done.by_calls.clear();
		}
		Ok( done )
	}
}

pub( super ) fn show_clash( collection: &Collection , id: &str , name: String , clash: Clash ) -> Json {
	let parts = [
		( "collection" , collection.name.as_str().into() ) ,
		( "id" , id.into() ) ,
		( "name" , name.into() ) ,
	];
	let path = clash.path.map( |path| ( "field" , path.to_string().into() ) );
	let value = clash.value.map( |value| ( "value" , value ) );
	Json::object( parts.into_iter().chain( path ).chain( value ) )
}

impl Docs {
	/// Says what would be taken back or done again next, without doing it.
	pub( super ) fn next_action( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let direction = read_direction( input )?;
		instance.database.view( |tx| {
			let target = Target::find( tx , reach , direction , None , &Empty::default() )?;
			Ok( Json::Object( describe_action( tx , call , &target )? ) )
		})
	}

	pub( super ) fn undo( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.take( call , input , Direction::Undo )
	}

	pub( super ) fn redo( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.take( call , input , Direction::Redo )
	}

	/// Does it if the host can open all of it, and gives the shell the notes otherwise.
	fn take( &self , call: &Call , input: &Input , direction: Direction ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let wanted = input.value( "action" ).map( |_| read_uuid( input , "action" ) ).transpose()?;
		let empty = Empty::default();
		let ( mut target , all , may ) = instance.database.view( |tx| {
			let target = Target::find( tx , reach , direction , wanted , &empty )?;
			let all = groups( tx , target.action.standing )?;
			let mut may = shares::can_take( &Sight::new( tx , reach.account ) , tx , &all )?;
			for group in &all {
				if let Subject::Doc( doc ) = group.subject {
					may &= !group.weight.is_too_large()
						&& !group.is_too_much_now( tx , &instance , doc )?;
				}
			}
			Ok( ( target , all , may ) )
		})?;
		// The shell takes back a share too.
		let is_sealed = all.iter().any( |group| group.is_sealed() || group.share().is_some() );
		if is_sealed && call.caller.kind() == Kind::Key {
			// The notes open in a browser only.
			return Err( Failure::end_to_end().into() );
		}
		if target.action.is_outside || !may {
			// The next press is about what came before it.
			instance.database.update( |tx| {
				// More can have joined it since it was read.
				let Some( action ) = actions::find( tx , target.id )? else { return Ok( () ) };
				actions::save( tx , target.id , &Action { is_passed: true , ..action } )
			})?;
			return Err( Failure::cannot_undo().into() );
		}
		let mut skip = input.flag( "skip_clashes" )?;
		if all.iter().any( |group| group.call().is_some() ) {
			// The shell looks for clashes first, and then asks for this.
			if is_sealed && !input.flag( "calls" )? {
				let before = input.optional_number( "before" )?;
				return self.give( call , reach , &instance , &target , before );
			}
			if !is_sealed && !skip {
				self.check_clashes( call , reach , &instance , &target )?;
			}
			self.take_calls( call , reach , &instance , &target , &all )?;
			// What is in the way now is what those lambdas saved, and they have the last word.
			skip = true;
			// Nobody else can have begun with it, but the calls have changed it.
			target = instance
				.database
				.view( |tx| Target::find( tx , reach , direction , Some( target.id ) , &empty ) )?;
		}
		if is_sealed {
			let before = input.optional_number( "before" )?;
			return self.give( call , reach , &instance , &target , before );
		}
		let origin = target.origin( call , reach );
		self.save_as( origin , call , reach , &instance , &[] , |writer| {
			let target = Target::find( writer.tx , reach , direction , Some( target.id ) , &empty )?;
			let standing = target.action.standing;
			let groups = groups( writer.tx , standing )?;
			let ( most , clock ) = ( self.settings.limits.batch as usize , self.clock() );
			let mut shown = describe_action( writer.tx , call , &target )?;
			let mut done = Done::after_calls( writer.tx , &target )?;
			// If it does not fit into one step, nobody can put the first ones back.
			if groups.len() > most && !skip && target.action.taking.is_none() {
				writer.look_at( reach , &groups , &clock , &mut done )?;
				if !done.clashes.is_empty() {
					return Err( Failure::clashes( done.clashes ).into() );
				}
			}
			let ( clock , mut taken ) = ( self.clock() , 0 );
			for ( index , group ) in groups.iter().enumerate() {
				if index == most || index > 0 && clock.is_over() {
					break;
				}
				writer.take_group( reach , standing , group , &mut done )?;
				taken += 1;
			}
			if !done.clashes.is_empty() && !skip {
				// Then there is no rest to ask about.
				let is_all = taken == groups.len() && done.changed.is_empty();
				return Err( Failure::clashes( done.clashes ).with( "is_all" , is_all ).into() );
			}
			let ( by , more ) = writer.close( &target )?;
			shown.extend( [
				( "by".to_owned() , by.into() ) ,
				( "more".to_owned() , more.into() ) ,
				( "changed".to_owned() , Json::List( done.changed ) ) ,
				( "clashes".to_owned() , Json::List( done.clashes ) ) ,
			]);
			Ok( Json::Object( shown ) )
		})
	}

	fn give(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		target: &Target ,
		before: Option<u64> ,
	) -> Result<Json> {
		let give = |tx: &Tx| self.give_notes( tx , call , reach , instance , target , before );
		instance.database.view( give )
	}

	/// Fails if someone changed something since. Nothing is saved.
	fn check_clashes(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Arc<Instance> ,
		target: &Target ,
	) -> Result<()> {
		let who = Who {
			account: reach.account ,
			action: call.action_id ,
			keyed: None ,
			opens: None ,
			now: None ,
			origin: Some( target.origin( call , reach ) ) ,
		};
		self.commit( instance , who , |writer| {
			let mut done = Done::default();
			let groups = groups( writer.tx , target.action.standing )?;
			writer.look_at( reach , &groups , &self.clock() , &mut done )?;
			if done.clashes.is_empty() {
				Ok( () )
			} else {
				Err( Failure::clashes( done.clashes ).into() )
			}
		})
	}

	/// Has the lambdas take back what others did elsewhere, the last one first. Each that
	/// worked is not done again if a later one fails.
	fn take_calls(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		target: &Target ,
		groups: &[ Group ] ,
	) -> Result<()> {
		let taker = self.taker.get().ok_or_else( Failure::cannot_undo )?;
		let origin = target.origin( call , reach );
		for ( one , done ) in groups.iter().filter_map( Group::call ) {
			taker.take_back( call , origin.about.clone() , target.id , done )?;
			instance.database.update( |tx| {
				let now = Timestamp::now();
				let mut recorder = Recorder::new( origin.clone() , now );
				let part = Part::of_call( Uuid::random() , call.action_id , now );
				recorder.add( tx , part , &Kept::Call( done.clone() ) )?;
				let by = recorder.id( tx )?;
				recorder.finish( tx )?;
				actions::mark_back( tx , target.action.standing , one.number )?;
				let action =
					actions::find( tx , target.id )?.ok_or_else( Failure::nothing_to_undo )?;
				actions::save( tx , target.id , &Action { taking: Some( by ) , ..action } )
			})?;
		}
		Ok( () )
	}

	/// What the shell needs to take back what only it can open.
	fn give_notes(
		&self ,
		tx: &Tx ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		target: &Target ,
		before: Option<u64> ,
	) -> Result<Json> {
		let mut shown = describe_action( tx , call , target )?;
		let ( mut docs , mut size , mut permits , mut next ) =
			( Vec::new() , 0 , Permits::default() , None );
		let ( mut given , known ) = ( Vec::new() , instance.collections.all() );
		let all = groups( tx , target.action.standing )?;
		let has_calls = all.iter().any( |group| group.call().is_some() );
		let oldest = all.last().map( |last| last.changes[ 0 ].1.number );
		let sight = Sight::new( tx , reach.account );
		for group in all {
			let number = group.changes[ 0 ].1.number;
			// Those of the host come with the rest that the shell leaves to it.
			if group.call().is_some() || matches!( group.subject , Subject::Schedule( _ ) ) {
				continue;
			}
			if before.is_some_and( |before| number >= before ) {
				continue;
			}
			let uuid = group.subject.id();
			if let Some( share ) = group.share() {
				if before.is_none() {
					let shown = shares::show( tx , share , shares::names_in( reach , &known ) )?;
					given.push( Json::object( [ ( "uuid" , uuid.into() ) , ( "share" , shown ) ] ) );
				}
				continue;
			}
			let collection = collection_of( reach , instance , group.collection )?;
			let mut one = Object::from( [
				( "collection".to_owned() , collection.name.as_str().into() ) ,
				( "uuid".to_owned() , uuid.into() ) ,
				( "parts".to_owned() , ( group.changes.len() as u64 ).into() ) ,
			]);
			let mut reading = Held::of( room::Share::Answers );
			if group.is_sealed() {
				let bytes: u64 = group.changes.iter().map( |( _ , one )| one.part.size ).sum();
				if size + bytes > self.settings.limits.call && !docs.is_empty() {
					break;
				}
				if !reading.grow( usize::try_from( bytes )? ) {
					return Err( Failure::no_room().into() );
				}
				let place = doc_place( collection.id , uuid );
				let meta: Meta = tx.get( DOC_META , &place )?.context( "a note has no doc" )?;
				if meta.gone.is_some() {
					// What would come back. The shell knows the rest by itself.
					let ( was , body ) =
						super::trash::last_state( tx , collection.id , uuid , &meta )?;
					let mut shown = describe( &sight , &was , ( collection.id , uuid ) , false )?;
					let sealed =
						was.sealed.as_ref().map( |sealed| sealed.show( &was , &body , false ) );
					shown.extend( sealed.map( |sealed| ( "sealed".to_owned() , sealed ) ) );
					one.insert( "was".to_owned() , Json::Object( shown ) );
					size += permits.add( tx , &was )?;
				}
				let mut notes = Vec::new();
				for ( action , one ) in &group.changes {
					let Kept::Sealed( note ) = actions::note( tx , *action , one.number )? else {
						continue;
					};
					size += permits.add_note( tx , &note )?;
					notes.push( show_note( one , &note , None ) );
				}
				one.insert( "notes".to_owned() , Json::List( notes ) );
			}
			let one = Json::Object( one );
			drop( reading );
			let own = size_of( &one );
			if size + own > self.settings.limits.call && !docs.is_empty() {
				break;
			}
			call.hold( &one , own )?;
			size += own;
			next = Some( number );
			docs.push( one );
		}
		let is_all = next.is_none_or( |next| oldest.is_none_or( |oldest| oldest >= next ) );
		shown.extend( [
			( "standing".to_owned() , target.action.standing.into() ) ,
			( "docs".to_owned() , Json::List( docs ) ) ,
			( "shares".to_owned() , Json::List( given ) ) ,
			( "has_calls".to_owned() , has_calls.into() ) ,
			( "before".to_owned() , next.filter( |_| !is_all ).into() ) ,
		]);
		shown.extend(
			permits.field( tx )?.into_iter().map( |( name , value )| ( name.to_owned() , value ) ) ,
		);
		Ok( Json::Object( shown ) )
	}

	/// Saves what a shell made of the notes, and takes back what it left to the host.
	pub( super ) fn undo_batch(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		undoes: &Undoes ,
		entries: Vec<Entry> ,
	) -> Result<Json> {
		let empty = Empty::default();
		let find = |tx: &Tx| {
			let target = Target::find( tx , reach , undoes.direction , Some( undoes.action ) , &empty )?;
			if target.action.standing != undoes.standing {
				return Err( Failure::changed( None ).into() );
			}
			Ok( target )
		};
		let origin = instance.database.view( find )?.origin( call , reach );
		self.save_as( origin , call , reach , instance , &[] , |writer| {
			let target = find( writer.tx )?;
			let groups = groups( writer.tx , undoes.standing )?;
			let ( mut done , mut results ) = ( Done::after_calls( writer.tx , &target )? , Vec::new() );
			for group in &groups {
				if matches!( group.subject , Subject::Schedule( _ ) ) {
					writer.take_group( reach , undoes.standing , group , &mut done )?;
				}
			}
			for entry in entries {
				let subject = match &entry {
					Entry::Sealed( put ) => put.doc() ,
					Entry::Own { subject , .. } => *subject ,
				};
				let group = groups.iter().find( |group| group.subject.id() == subject );
				let group = group.ok_or_else( || Failure::changed( None ) )?;
				match entry {
					Entry::Sealed( put ) => {
						// More of it can have come in since the shell asked.
						if put.parts != Some( group.changes.len() as u64 ) {
							return Err( Failure::changed( None ).into() );
						}
						results.push( writer.put_sealed( *put )? );
						writer.mark( undoes.standing , group )?;
					}
					Entry::Own { leave: true , .. } => {
						writer.mark( undoes.standing , group )?;
						results.push( Json::Null );
					}
					Entry::Own { .. } => {
						writer.take_group( reach , undoes.standing , group , &mut done )?;
						results.push( Json::Null );
					}
				}
			}
			if !done.clashes.is_empty() && !undoes.skip {
				return Err( Failure::clashes( done.clashes ).into() );
			}
			let has_steps = writer.recorder.as_ref().is_some_and( Recorder::has_steps );
			let ( by , more ) = writer.close( &target )?;
			Ok( Json::object( [
				( "by" , by.into() ) ,
				( "more" , more.into() ) ,
				( "is_final" , ( !has_steps ).into() ) ,
				( "results" , Json::List( results ) ) ,
				( "changed" , Json::List( done.changed ) ) ,
				( "clashes" , Json::List( done.clashes ) ) ,
			]))
		})
	}
}

/// What a message about an action says, and whether it was done in a browser like this one.
fn describe_action(
	tx: &Tx ,
	call: &Call ,
	Target { id , action , direction }: &Target ,
) -> Result<Object> {
	let mut names = Vec::new();
	let sight = Sight::new( tx , action.account );
	for one in actions::newest( tx , action.standing , 3 )? {
		let ( collection , subject ) = ( one.part.collection , one.part.subject );
		if let Subject::Doc( doc ) = subject {
			let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
			if !meta.map( |meta| knows( &sight , &meta ) ).transpose()?.unwrap_or( false ) {
				continue;
			}
		}
		match ( subject , actions::note( tx , action.standing , one.number )? ) {
			( _ , Kept::Schedule( changed ) ) => names.push( changed.name().into() ) ,
			( Subject::Doc( _ ) , Kept::Open( note ) ) => {
				names.push( Note::read( note.as_bytes() )?.name.into() );
			}
			_ => {}
		}
	}
	let shown = [
		( "action" , ( *id ).into() ) ,
		( "direction" , show_direction( *direction ) ) ,
		( "view" , action.about.view.as_str().into() ) ,
		( "label" , action.about.label.clone().into() ) ,
		( "is_here" , ( action.about.browser == call.about.browser ).into() ) ,
		( "browser" , action.about.browser.as_str().into() ) ,
		( "at" , action.last.into() ) ,
		( "names" , Json::List( names ) ) ,
	];
	Ok( shown.map( |( name , value )| ( name.to_owned() , value ) ).into() )
}

/// A doc as it is before something of it is taken back.
struct Now {
	id: String ,
	meta: Meta ,
	was_there: bool ,
	data: Object ,
	/// The memory for what the changes say, where all of that is noted again.
	_held: Option<Held> ,
}

impl Writer<'_> {
	/// Notes that the changes of a doc are taken back.
	fn mark( &self , standing: Uuid , group: &Group ) -> Result<()> {
		for ( _ , one ) in &group.changes {
			actions::mark_back( self.tx , standing , one.number )?;
		}
		Ok( () )
	}

	/// Says what someone changed since, without saving anything.
	fn look_at(
		&mut self ,
		reach: &Reach ,
		groups: &[ Group ] ,
		clock: &Clock ,
		done: &mut Done ,
	) -> Result<()> {
		for group in groups {
			if clock.is_over() {
				return Ok( () );
			}
			if let Subject::Doc( doc ) = group.subject {
				let collection = collection_of( reach , self.instance , group.collection )?;
				let ( now , outcome ) = self.outcome( &collection , doc , group , false )?;
				let name = actions::name_of( &now.data , collection.keep.name_field.as_ref() );
				let clashes = outcome.clashes.into_iter();
				done.clashes.extend(
					clashes.map( |clash| show_clash( &collection , &now.id , name.clone() , clash ) ) ,
				);
			}
		}
		Ok( () )
	}

	/// What a doc is now, and what it would be without the changes.
	fn outcome(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		group: &Group ,
		is_noted: bool ,
	) -> Result<( Now , Outcome )> {
		let place = doc_place( collection.id , doc );
		let meta: Meta = self.tx.get( DOC_META , &place )?.context( "a note has no doc" )?;
		let id = meta.id.clone();
		// One whose time is over is deleted first.
		let ( _ , meta ) = self.look_up( collection , &id )?.context( "a note has no doc" )?;
		check_right( &self.sight , &meta , Can::Change )?;
		let was_there = meta.gone.is_none();
		let ( data , _held ) = if was_there {
			read_data( self.tx , self.instance , collection.id , doc , &meta )?
		} else {
			let ( was , body ) = self.before_trash( collection.id , doc , &meta )?;
			self.open_state( collection , doc , &was , &body )?
		};
		if is_noted && group.weight.is_too_large()
			|| group.weight.is_too_much( 0 , count( &data ) )
			|| group.is_too_much_now( self.tx , self.instance , doc )?
		{
			return Err( Failure::cannot_undo().into() );
		}
		let kept = is_noted.then( || group.weight.hold( true ) ).transpose()?;
		let outcome = group.take_back( self.tx , was_there , &data , is_noted )?;
		Ok( ( Now { id , meta , was_there , data , _held: kept } , outcome ) )
	}

	/// Takes back the changes of one doc or file.
	fn take_group(
		&mut self ,
		reach: &Reach ,
		standing: Uuid ,
		group: &Group ,
		done: &mut Done ,
	) -> Result<()> {
		if let Subject::Schedule( id ) = group.subject {
			self.take_schedule( id , group , done )?;
			return self.mark( standing , group );
		}
		let collection = collection_of( reach , self.instance , group.collection )?;
		match group.subject {
			Subject::Doc( doc ) => self.take_doc( &collection , doc , group , false , done )? ,
			Subject::File( file ) => self.take_file( &collection , file , group , done )? ,
			Subject::Call( _ ) | Subject::Schedule( _ ) => {
				return Err( Failure::cannot_undo().into() );
			}
		}
		self.mark( standing , group )
	}

	/// Puts a schedule back as it was.
	fn take_schedule( &mut self , id: Uuid , group: &Group , done: &mut Done ) -> Result<()> {
		let recorder = self.recorder.as_mut().context( "an undo has no action" )?;
		let who = ( self.account , self.now );
		if let Some( name ) = schedules::take_back( self.tx , recorder , who , id , &group.schedules() )?
		{
			done.clashes.push( Json::object( [
				( "collection" , "".into() ) ,
				( "id" , id.into() ) ,
				( "name" , name.into() ) ,
			]));
		}
		Ok( () )
	}

	/// The same for the changes of many actions. Those stay as they are, because this is one
	/// more, and what it notes is only the difference.
	pub fn take_all(
		&mut self ,
		collection: &Collection ,
		group: &Group ,
		done: &mut Done ,
	) -> Result<()> {
		match group.subject {
			Subject::Doc( doc ) => self.take_doc( collection , doc , group , true , done ) ,
			Subject::File( file ) => self.take_file( collection , file , group , done ) ,
			Subject::Call( _ ) | Subject::Schedule( _ ) => Ok( () ) ,
		}
	}

	fn take_doc(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		group: &Group ,
		is_whole: bool ,
		done: &mut Done ,
	) -> Result<()> {
		let ( Now { id , meta , was_there , data: before , _held } , mut outcome ) =
			self.outcome( collection , doc , group , !is_whole )?;
		if is_whole && outcome.is_there {
			outcome.changes = How::Whole.changes( &before , &outcome.data );
			if !was_there {
				outcome.changes.insert( 0 , Change::Restored );
			}
		}
		// The lambda wants it there.
		if was_there && !outcome.is_there && done.by_calls.contains( &doc ) {
			return Ok( () );
		}
		let clashes = outcome.clashes.into_iter();
		let known = actions::name_of( &before , collection.keep.name_field.as_ref() );
		done.clashes
			.extend( clashes.map( |clash| show_clash( collection , &id , known.clone() , clash ) ) );
		// The last one that chose a time, if nobody chose another since.
		let newest = &group.changes[ 0 ].1.part;
		let oldest = &group.changes[ group.changes.len() - 1 ].1.part;
		let time = if meta.delete_at == newest.delete_at.1 {
			oldest.delete_at.0.filter( |at| *at > self.now )
		} else {
			meta.delete_at
		};
		if outcome.changes.is_empty() && ( !outcome.is_there || time == meta.delete_at ) {
			return Ok( () );
		}
		let ( data , _ ) = if outcome.is_there {
			self.body( super::fields::What::Replace( outcome.data ) , Object::new() )?
		} else {
			( Object::new() , None )
		};
		let mut next = self.next_meta( collection , &meta , !outcome.is_there );
		if outcome.is_there {
			next.delete_at = time;
		}
		let shown = if outcome.is_there { &data } else { &before };
		let name = actions::name_of( shown , collection.keep.name_field.as_ref() );
		let noted = Noted { name , changes: outcome.changes };
		let key = doc_key( self.instance , doc , &meta )?;
		let shown = self.put( collection , ( doc , &key ) , Some( &meta ) , next , &data , Some( noted ) )?;
		let mut shown = shown;
		shown.insert( "collection".to_owned() , collection.name.as_str().into() );
		done.changed.push( Json::Object( shown ) );
		Ok( () )
	}

	fn take_file(
		&mut self ,
		collection: &Collection ,
		file: Uuid ,
		group: &Group ,
		done: &mut Done ,
	) -> Result<()> {
		let changes = group.files();
		if let Some( doc ) = attached::doc_of( self.tx , file )? {
			let meta: Option<Meta> = self.tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
			check_right( &self.sight , &meta.context( "a file has no doc" )? , Can::Change )?;
		}
		let who = ( self.account , self.now );
		let recorder = self.recorder.as_mut().context( "an undo has no action" )?;
		let Some( ( doc , is_clash ) ) = attached::take_back( self.tx , recorder , who , file , &changes )?
		else {
			return Ok( () );
		};
		let meta: Option<Meta> = self.tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
		let meta = meta.context( "a file has no doc" )?;
		if is_clash {
			done.clashes.push( show_clash(
				collection ,
				&meta.id ,
				String::new() ,
				Clash { path: None , value: None } ,
			));
		}
		let mut shown = answer( &meta , doc );
		shown.insert( "collection".to_owned() , collection.name.as_str().into() );
		shown.insert( "file".to_owned() , file.into() );
		done.changed.push( Json::Object( shown ) );
		Ok( () )
	}

	/// Whether something was shared in an action.
	fn has_shares( &self , target: &Target ) -> Result<bool> {
		let mut has_shares = false;
		actions::each_part( self.tx , target.id , |one| {
			has_shares = matches!( one.part.subject , Subject::Call( _ ) )
				&& matches!(
					actions::note( self.tx , target.id , one.number )? ,
					Kept::Call( LambdaCall { share: Some( _ ) , .. } )
				);
			Ok( has_shares )
		})?;
		Ok( has_shares )
	}

	/// Notes how far it got. It gives the action that took the target back, and whether something
	/// of it is left.
	fn close( &mut self , target: &Target ) -> Result<( Uuid , bool )> {
		let Target { id , action , direction } = target;
		let recorder = self.recorder.as_mut().context( "an undo has no action" )?;
		let by = recorder.id( self.tx )?;
		let has_steps = recorder.has_steps();
		let more = actions::is_left( self.tx , action.standing )?;
		let mut action = action.clone();
		if more {
			action.taking = Some( by );
		} else {
			( action.taking , action.standing ) = ( None , by );
			action.is_undone = *direction == Direction::Undo;
			let mut stack = actions::stack( self.tx , action.account , action.steps_of() )?;
			stack.retain( |one| one != id );
			// Nobody gets something again without a new question, so a share is not done again.
			let has_shares = self.has_shares( target )?;
			if action.is_undone && ( has_steps || !has_shares ) {
				stack.push( *id );
			}
			actions::save_stack( self.tx , action.account , action.steps_of() , &stack )?;
		}
		actions::save( self.tx , *id , &action )?;
		Ok( ( by , more ) )
	}
}
