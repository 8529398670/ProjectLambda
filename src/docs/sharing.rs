//! Who sees a doc besides its owner: where a new one goes, moving one to another list, giving it
//! away, and what the shell needs to do that with lists that people sign.

use std::collections::{ BTreeSet , HashMap };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::read::size_of;
use super::reader::Reader;
use super::write::Writer;
use super::written::Asked;
use super::{
	Docs , Meta , check_id , check_right , collection , doc_place , is_there , knows , no_doc , parse_body ,
	read_bytes , shares ,
};
use crate::actions::{ How , Origin };
use crate::collections::{ Collection , Encryption , SeenBy };
use crate::disk::Stage;
use crate::encryption::{ DocKey , Uuid , open_body , wrap_doc_key };
use crate::json::{ Json , Object , write_object };
use crate::keeping::trusted_now;
use crate::links;
use crate::lists::text::Can;
use crate::lists::{ self , Sight , Under };
use crate::notices::{ self , Notice , Thing };
use crate::people::{ Instance , Rank as Role };
use crate::store::{ DOC_META , Tx };
use crate::wire::{ Access , Call , Failure , Input , Reach };

/// How many lists are read at once.
const MOST_LISTS: usize = 500;

/// How many people and groups one answer has.
const MOST_FOUND: usize = 100;

/// What a caller says of who sees a new doc.
#[ derive( Clone , Debug , Default ) ]
pub( super ) struct Placing {
	/// The list that it goes under. Only the shell says that.
	list: Option<Uuid> ,
	/// The UUID or the name of a group.
	group: Option<String> ,
	others_can: Option<Can> ,
	/// Whether it is its maker's alone, whatever the collection says.
	only_me: bool ,
	/// What a lambda says of a doc in a collection that only lambdas write.
	pub seen_by: Option<Asked> ,
	pub can_send: Option<Asked> ,
}

impl Placing {
	pub fn read( input: &Input ) -> Result<Self , Failure> {
		let wrong = |_| Failure::bad_input( "list" , "list must be a UUID in lowercase." );
		let list = input.optional_text( "list" )?.map( str::parse ).transpose().map_err( wrong )?;
		let others_can = input.optional_text( "others_can" )?.map( |word| {
			let problem = "others_can must be read, add or change.";
			Can::read( word ).ok_or_else( || Failure::bad_input( "others_can" , problem ) )
		});
		let group = input.optional_text( "group" )?.map( str::to_owned );
		let ( others_can , only_me ) = ( others_can.transpose()? , input.flag( "only_me" )? );
		if only_me && ( list.is_some() || group.is_some() || others_can.is_some() ) {
			return Err( Failure::bad_input( "only_me" , "only_me does not go with a group." ) );
		}
		let seen_by = Asked::read( input , "seen_by" , false )?;
		let can_send = Asked::read( input , "can_send" , true )?;
		Ok( Self { list , group , others_can , only_me , seen_by , can_send } )
	}

	/// Whether this fits the collection. In a test nobody else is there, so it makes no difference
	/// then.
	pub fn check( &self , collection: &Collection , is_test: bool ) -> Result<() , Failure> {
		if collection.is_written() {
			if self.list.is_some() || self.group.is_some() || self.others_can.is_some() {
				let problem = "Here it is seen_by that says who can read a doc.";
				return Err( Failure::bad_input( "group" , problem ) );
			}
			return Ok( () );
		}
		if is_test || self.seen_by.is_none() && self.can_send.is_none() {
			return Ok( () );
		}
		let problem = "Only a collection that lists its lambdas under written_by has that.";
		Err( Failure::bad_input(
			if self.seen_by.is_some() { "seen_by" } else { "can_send" } ,
			problem ,
		))
	}

	/// Fails if a lambda asks for this with an end-to-end doc. It does not get the secret of any
	/// list.
	pub fn check_nothing( &self ) -> Result<() , Failure> {
		if self.list.is_none() && self.group.is_none() && self.others_can.is_none() {
			return Ok( () );
		}
		let problem = "A lambda cannot share an end-to-end doc. The page can do it.";
		Err( Failure::bad_input( "group" , problem ) )
	}
}

/// Whether somebody can add docs to a collection whose settings name these roles and groups. Each
/// role can do what the ones before it can.
pub( crate ) fn may_add( sight: &Sight , role: Role , names: Option<&[ String ]> ) -> Result<bool> {
	let Some( names ) = names else { return Ok( role > Role::Viewer ) };
	let is_high = names.iter().any( |name| {
		let least = Role::read( name );
		least.as_str() == name && role >= least
	});
	Ok( role > Role::Viewer && ( is_high || lists::is_in_any( sight , names )? ) )
}

/// Whether an account decides who else can use a doc.
pub( super ) fn may_share( sight: &Sight , doc: &Meta ) -> Result<bool> {
	let own = super::rights( sight , doc )?;
	let Some( own ) = own else { return Ok( false ) };
	Ok( own.manages || own.can == Can::Change && sight.is_own( doc.owner )? )
}

/// Finds a doc that is there, by its UUID.
fn find_there(
	tx: &Tx ,
	instance: &Instance ,
	( collection , doc ): ( Uuid , Uuid ) ,
) -> Result<Option<Meta>> {
	let all = instance.collections.all();
	let Some( collection ) = all.iter().find( |one| one.id == collection ) else { return Ok( None ) };
	let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
	Ok( meta.filter( |meta| super::is_there( collection , meta ) ) )
}

/// Whether a doc is there and an account decides who else can use it. What it gave away with a
/// link ends with that.
pub( crate ) fn is_shared_by(
	tx: &Tx ,
	instance: &Instance ,
	place: ( Uuid , Uuid ) ,
	account: Uuid ,
) -> Result<bool> {
	let Some( meta ) = find_there( tx , instance , place )? else { return Ok( false ) };
	may_share( &Sight::new( tx , account ) , &meta )
}

/// Whether a doc is there and an account can read it.
pub( crate ) fn is_read_by(
	tx: &Tx ,
	instance: &Instance ,
	place: ( Uuid , Uuid ) ,
	account: Uuid ,
) -> Result<bool> {
	let Some( meta ) = find_there( tx , instance , place )? else { return Ok( false ) };
	super::knows( &Sight::new( tx , account ) , &meta )
}

impl Writer<'_> {
	/// Fails if the account cannot add docs to a collection.
	pub fn check_add( &self , collection: &Collection ) -> Result<()> {
		if collection.is_written() {
			return Ok( () );
		}
		let Some( names ) = &collection.sharing.can_add else { return Ok( () ) };
		let role = self.docs.people.role_of( self.account )?;
		if may_add( &self.sight , role , Some( names ) )? {
			Ok( () )
		} else {
			Err( Failure::not_allowed( "You cannot add docs here." ).into() )
		}
	}

	/// Whether the account decides who else can use a doc.
	pub fn may_share( &self , doc: &Meta ) -> Result<bool> {
		may_share( &self.sight , doc )
	}

	/// The list that a new doc goes under, if the host can read it.
	pub fn place( &self , collection: &Collection , asked: &Placing ) -> Result<Option<Under>> {
		if collection.is_written() {
			let only_me = asked.only_me.then_some( &Asked::Maker );
			return self.place_written( collection , asked.seen_by.as_ref().or( only_me ) );
		}
		if let Some( list ) = asked.list {
			let under = self.newest_of( list )?;
			self.check_list( None , Some( under ) , false )?;
			return Ok( Some( under ) );
		}
		if asked.only_me {
			return Ok( None );
		}
		let usual = &collection.sharing;
		let seen_by = if asked.group.is_some() { SeenBy::Group } else { usual.seen_by };
		let mut can = asked.others_can.or( usual.others_can );
		let group = match seen_by {
			SeenBy::Maker | SeenBy::Nobody => return Ok( None ) ,
			SeenBy::Everyone => {
				can = can.or( Some( Can::Read ) );
				let id = lists::everyone_of( self.instance.id );
				let is_made = self.sight.list( id )?.is_some();
				is_made.then_some( id ).ok_or_else( || {
					Failure::needs_group(
						"An admin has to open the app once before others can use it." ,
					)
				})?
			}
			SeenBy::Group => {
				let by = if asked.group.is_some() {
					lists::NamedBy::AdminOrSelf
				} else {
					lists::NamedBy::Admin
				};
				let name = asked.group.as_ref().or( usual.group.as_ref() );
				let name = name
					.ok_or_else( || Failure::needs_group( "Say which group the doc is for." ) )?;
				lists::group_for( &self.sight , name , by )?.ok_or_else( || {
					Failure::needs_group( "You are in no group with that name." )
				})?
			}
		};
		// Whoever can only read there adds nothing either.
		let own = self.sight.in_list( group )?.map( |own| own.can );
		if own.is_none_or( |own| own < Can::Add ) {
			return Err( Failure::read_only().into() );
		}
		lists::place( self.tx , self.account , collection.id , ( group , can ) , self.now ).map( Some )
	}

	pub( super ) fn newest_of( &self , list: Uuid ) -> Result<Under> {
		let found = self.sight.list( list )?.ok_or_else( Failure::sharing_changed )?;
		Ok( Under { list , number: found.number , secret: found.secret.number } )
	}
}

impl Docs {
	/// Puts a doc that the host can read under another list.
	pub( super ) fn move_to_list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		let list = read_id( input , "list" )?;
		self.save( call , reach , &instance , &[] , |writer| {
			let ( doc , old ) = Self::find_to_share( writer , &collection , id )?;
			if old.sealed.is_some() {
				return Err( Failure::end_to_end().into() );
			}
			let under = writer.newest_of( list )?;
			writer.check_list( Some( &old ) , Some( under ) , false )?;
			writer.put_under( &collection , doc , &old , Some( under ) ).map( Json::Object )
		})
	}

	/// Finds a doc that is there for the shell of somebody who decides who can use it.
	fn find_to_share(
		writer: &mut Writer ,
		collection: &Collection ,
		id: &str ,
	) -> Result<( Uuid , Meta )> {
		let found = writer.look_up( collection , id )?;
		let found = found.filter( |( _ , meta )| is_there( collection , meta ) );
		let ( doc , meta ) = found.ok_or_else( no_doc )?;
		check_right( &writer.sight , &meta , Can::Read )?;
		if !writer.may_share( &meta )? {
			let message = "Only somebody who manages the doc can do that.";
			return Err( Failure::not_allowed( message ).into() );
		}
		Ok( ( doc , meta ) )
	}

	/// Gives the key of a doc that the host can read, to a browser that is about to seal the doc
	/// with a new one. Its files stay under the one that they have.
	pub( super ) fn key_of( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		instance.database.view( |tx| {
			let sight = Sight::new( tx , reach.account );
			let found = super::find( tx , &instance , collection.id , id )?;
			let found = found.filter( |( _ , meta )| is_there( &collection , meta ) );
			let ( doc , meta ) = found.ok_or_else( no_doc )?;
			check_right( &sight , &meta , Can::Change )?;
			if meta.sealed.is_some() {
				return Err( Failure::end_to_end().into() );
			}
			let key = super::doc_key( &instance , doc , &meta )?;
			let body = tx.body( &doc_place( collection.id , doc ) )?.context( "a doc has no body" )?;
			let reader = Reader::new( tx , &instance , &collection , call )?;
			let ( data , _held ) = reader.data_of( doc , &meta , &body )?.context( "a doc is closed" )?;
			Ok( Json::object( [
				( "revision" , meta.revision.into() ) ,
				// As text, so that no JSON reader on the way loses digits.
				( "data" , write_object( &data ).into() ) ,
				( "key" , key.show().into() ) ,
				( "files_keys" , meta.files_keys.into() ) ,
				( "new_files" , meta.has_new_files.into() ) ,
			]))
		})
	}

	/// Lets the host read a doc that it could not, with the key that the doc has. The browser has
	/// checked that the person allowed it.
	pub( super ) fn open_up( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		let revision = input.optional_number( "revision" )?;
		let wrong = || Failure::bad_input( "key" , "This is not the key of the doc." );
		let key = DocKey::read( read_bytes( input , "key" )? ).ok_or_else( wrong )?;
		self.save( call , reach , &instance , &[] , |writer| {
			let ( doc , old ) = Self::find_to_share( writer , &collection , id )?;
			if old.sealed.is_none() || writer.is_closed( &collection ) {
				let problem = "This doc does not have to be opened.";
				return Err( Failure::bad_input( "id" , problem ).into() );
			}
			if revision != Some( old.revision ) {
				return Err( Failure::changed( Some( old.revision ) ).into() );
			}
			let body = writer.tx.body( &doc_place( collection.id , doc ) )?;
			let body = body.context( "a doc has no body" )?;
			let body = open_body( &key , doc , old.revision , &body ).map_err( |_| wrong() )?;
			let ( data , _held ) = parse_body( &body )?;
			writer.take_room( body.len() as u64 )?;
			// The host cannot open what the notes say until now.
			crate::actions::forget( writer.tx , collection.id , Some( doc ) )?;
			let mut meta = writer.next_meta( &collection , &old , false );
			( meta.mode , meta.sealed ) = ( Encryption::HostReadable , None );
			let wrapped = wrap_doc_key( &instance.keys.doc_keys , doc , &key );
			meta.key = URL_SAFE_NO_PAD.encode( wrapped );
			let noted = writer.noted( &collection , How::Whole , &data , &data );
			writer
				.put( &collection , ( doc , &key ) , Some( &old ) , meta , &data , noted )
				.map( Json::Object )
		})
	}

	/// Gives a doc another owner, who has to be able to open it already.
	pub( super ) fn give_away( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		let to = read_id( input , "account" )?;
		let nobody = || Failure::bad_input( "account" , "This person cannot open the doc yet." );
		let others = self.people.others_in( instance.id , false )?;
		if !others.iter().any( |one| one.id == to && one.role > Role::Viewer ) {
			return Err( nobody().into() );
		}
		let done = self.save( call , reach , &instance , &[] , |writer| {
			let ( doc , meta ) = Self::find_to_share( writer , &collection , id )?;
			if !knows( &Sight::new( writer.tx , to ) , &meta )? {
				return Err( nobody().into() );
			}
			if meta.owner != to {
				let place = doc_place( collection.id , doc );
				let size = writer.tx.body( &place )?.map_or( 0 , |body| body.len() as u64 );
				self.people.take_storage( writer.tx , to , size )?;
				writer.pass_on( collection.id , doc , meta , to )?;
			}
			Ok( Json::Null )
		})?;
		// The memory has the owner of each doc too.
		self.indexes.hold().forget( collection.stamp );
		Ok( done )
	}

	/// Gives lists with all that a browser needs to check them and to open what is under them. One
	/// that the account does not get to is left out, as is one that is not there.
	pub( super ) fn read_lists( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let wanted = input.objects( "lists" )?;
		let wrong = || Failure::bad_input( "lists" , "Give up to 500 lists, each with an id." );
		if wanted.len() > MOST_LISTS {
			return Err( wrong().into() );
		}
		let is_owner = self.people.role_of( reach.account )? == Role::Owner;
		let known = if is_owner { self.known_in( &instance )? } else { HashMap::new() };
		instance.database.view( |tx| {
			let mut items = Vec::new();
			for one in &wanted {
				let id: Uuid = one.text( "id" )?.parse().map_err( |_| wrong() )?;
				let after = one.optional_number( "after" )?.unwrap_or( 0 );
				let is_lost = |list: &_| is_owner && lists::is_lost( list , &known );
				if let Some( mut item ) = lists::read( tx , reach.account , id , after , is_lost )? {
					if let Json::Object( item ) = &mut item {
						let accounts = super::rights::opened_by_keys( tx , id )?;
						let accounts = accounts.into_iter().map( Json::from ).collect();
						item.insert( "opened_by_keys".to_owned() , Json::List( accounts ) );
					}
					call.hold( &item , size_of( &item ) )?;
					items.push( item );
				}
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// The accounts of an instance, with the numbers of their newest keys.
	fn known_in( &self , instance: &Instance ) -> Result<HashMap<Uuid , Option<u64>>> {
		// Lists go on naming an account that was merged, and the one that stands for it opens them with
		// its keys. So that one is not gone here.
		let all = self.people.others_in( instance.id , true )?.into_iter();
		Ok( all.filter( |one| !one.is_gone ).map( |one| ( one.id , one.key_number ) ).collect() )
	}

	/// Whoever signs a list, with what they are in the instance.
	fn signer( &self , reach: &Reach , instance: &Instance ) -> Result<lists::Signer> {
		let role = self.people.role_of( reach.account )?;
		Ok( lists::Signer {
			account: reach.account ,
			keys: self.people.account_keys( reach.account )? ,
			is_owner: role == Role::Owner ,
			is_admin: role >= Role::Admin ,
			is_viewer: role == Role::Viewer ,
			everyone: lists::everyone_of( instance.id ) ,
		})
	}

	/// Moves somebody from one group into another. Both signed versions are saved together, so
	/// nobody is in both or in neither.
	pub( super ) fn move_to_group( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let read = |name| lists::Change::read( &Input::from( input.object( name )?.clone() ) );
		let ( out , into ) = ( read( "from" )? , read( "to" )? );
		let wrong = || Failure::bad_input( "to" , "Name two different groups." );
		let ( first , second ) = ( out.group().ok_or_else( wrong )? , into.group().ok_or_else( wrong )? );
		if first.0 == second.0 {
			return Err( wrong().into() );
		}
		let from = self.signer( reach , &instance )?;
		self.check_coming( &instance , from.account , &into )?;
		let known = self.known_in( &instance )?;
		instance.database.update( |tx| {
			let mut size = 0;
			for change in [ &out , &into ] {
				size += if change.needs_room( tx )? { change.size() } else { 0 };
			}
			if size > 0 {
				let room = self.settings.space.left_in( Stage::OnlyDocs )?;
				room.checked_sub( size ).ok_or_else( Failure::out_of_space )?;
				self.people.take_storage( tx , reach.account , size )?;
			}
			let now = trusted_now();
			out.save( tx , &from , &known , now )?;
			into.save( tx , &from , &known , now )
		})?;
		self.people.came_to( second.0 , &second.1 )?;
		// An app can be for a group only.
		self.people.end_lost( instance.id )?;
		if instance.follows().opens_any() {
			self.people.close_escrow( &instance )?;
		}
		Ok( Json::Null )
	}

	/// Saves a new version of a list, that a browser of the account signed.
	pub( super ) fn save_list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let change = lists::Change::read( input )?;
		let from = self.signer( reach , &instance )?;
		let known = self.known_in( &instance )?;
		let ( group , size , list ) = ( change.group() , change.size() , change.id() );
		self.check_coming( &instance , from.account , &change )?;
		let share = shares::read_what( reach , &instance , input , list )?;
		let ( done , new ) = instance.database.update( |tx| {
			if change.needs_room( tx )? {
				let room = self.settings.space.left_in( Stage::OnlyDocs )?;
				room.checked_sub( size ).ok_or_else( Failure::out_of_space )?;
				self.people.take_storage( tx , reach.account , size )?;
			}
			let before = share.map( |what| shares::members_before( tx , what ) ).transpose()?;
			let had = before.clone().unwrap_or_default();
			let done = change.save( tx , &from , &known , trusted_now() )?;
			if let ( Some( what ) , Some( before ) ) = ( share , before ) {
				let origin = Origin::of( call , reach );
				shares::record( tx , origin , what , &before , list , call.action_id )?;
			}
			let new = share.map_or_else(
				|| Ok( BTreeSet::new() ) ,
				|_| {
					let mut new = lists::accounts_in( tx , list )?;
					let old = lists::fronts( tx , lists::people_on( tx , &had )? )?;
					new.retain( |account| *account != reach.account && !old.contains( account ) );
					anyhow::Ok( new )
				} ,
			)?;
			Ok( ( done , new ) )
		})?;
		if let Some( what ) = share {
			notices::tell_shared( &self.people , reach.account , &new , what )?;
		}
		if let Some( ( id , members ) ) = group {
			self.people.came_to( id , &members )?;
			// An app can be for a group only.
			self.people.end_lost( instance.id )?;
		}
		if instance.follows().opens_any() {
			self.people.close_escrow( &instance )?;
		}
		Ok( done )
	}

	/// Refuses to put somebody on a list whom the caller does not find, because of a link between
	/// instances. Everybody is on the list of everybody, whoever it is that keeps it.
	fn check_coming( &self , instance: &Instance , from: Uuid , change: &lists::Change ) -> Result<()> {
		let new = instance.database.view( |tx| change.comes( tx ) )?;
		if new.is_empty() || change.id() == lists::everyone_of( instance.id ) {
			return Ok( () );
		}
		if new.is_disjoint( &self.people.hidden_from( from )? ) {
			return Ok( () );
		}
		Err( Failure::bad_input( "list" , "Somebody on the list is not in this instance." ).into() )
	}

	/// Who should open the host, because a list that they manage waits for their browser.
	pub( crate ) fn lists_to_tell( &self , now: Timestamp ) -> Result<Vec<Thing>> {
		let mut found = Vec::new();
		for instance in self.people.instances() {
			let known = self.known_in( &instance )?;
			for account in known.keys() {
				let waits =
					instance.database.view( |tx| lists::waits_for( tx , *account , &known ) )?;
				let person =
					self.people.database().view( |tx| self.people.who_hears( tx , *account ) )?;
				if let ( true , Some( person ) ) = ( waits , person ) {
					let notice = Notice::of_host(
						"told.list_waits" ,
						&[ ( "instance" , &instance.name() ) ] ,
						"/" ,
						now ,
					);
					let notice = Notice { account: Some( *account ) , ..notice };
					found.push( Thing { person , about: format!( "lists {account}" ) , notice } );
				}
			}
		}
		Ok( found )
	}

	/// Says what this browser can do for the lists that its account manages.
	pub( super ) fn lists_due( &self , call: &Call , _: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let role = self.people.role_of( reach.account )?;
		let others = self.people.others_in( instance.id , false )?;
		let is_used =
			instance.collections.all().iter().any( |one| one.sharing.seen_by == SeenBy::Everyone );
		let counted = instance.database.view( |tx| {
			let mut counted = Vec::new();
			for one in &others {
				if lists::counts( tx , one.id )? {
					counted.push( one );
				}
			}
			Ok( counted )
		})?;
		let everyone =
			( role >= Role::Admin && ( counted.len() > 1 || is_used ) ).then( || lists::Everyone {
				id: lists::everyone_of( instance.id ) ,
				accounts: counted
					.iter()
					.map( |one| ( one.id , one.role > Role::Viewer , one.role >= Role::Admin ) )
					.collect() ,
			});
		let known = self.known_in( &instance )?;
		let coming = self.people.coming_to( instance.id )?;
		instance.database.view( |tx| {
			let is_owner = role == Role::Owner;
			let mut found = lists::due( tx , reach.account , &known , is_owner , everyone.as_ref() )?;
			let mut joins = Vec::new();
			for ( group , accounts ) in &coming {
				let missing = lists::missing_in( tx , reach.account , *group , accounts )?;
				let there = others.iter().filter( |one| missing.contains( &one.id ) );
				let shown = there.map( |one| {
					let can = if one.role > Role::Viewer { "change" } else { "read" };
					Json::object( [ ( "account" , one.id.into() ) , ( "can" , can.into() ) ] )
				});
				let shown: Vec<_> = shown.collect();
				if !shown.is_empty() {
					joins.push( Json::object( [
						( "id" , ( *group ).into() ) ,
						( "accounts" , Json::List( shown ) ) ,
					]));
				}
			}
			if let Json::Object( found ) = &mut found {
				let links = links::waiting( tx , reach.account , trusted_now() )?;
				found.insert( "links".to_owned() , Json::List( links ) );
				found.insert( "joins".to_owned() , Json::List( joins ) );
			}
			Ok( found )
		})
	}

	/// The groups that the account is in. Admins can ask for all of them.
	pub( super ) fn list_groups( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let all = input.flag( "all" )?;
		if all && self.people.role_of( reach.account )? < Role::Admin {
			return Err( Failure::role_too_low().into() );
		}
		instance.database.view( |tx| {
			let mut items = lists::groups_of( &Sight::new( tx , reach.account ) , all )?;
			let joined = lists::joined( tx )?;
			items.retain( |one| group_id( one ).is_none_or( |id| !joined.contains_key( &id ) ) );
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	fn is_admin( &self , reach: &Reach ) -> Result<bool> {
		Ok( self.people.role_of( reach.account )? >= Role::Admin )
	}

	pub( super ) fn rename_group( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let ( id , who ) = ( read_id( input , "id" )? , ( reach.account , self.is_admin( reach )? ) );
		let name = input.text( "name" )?;
		instance.database.update( |tx| lists::rename_group( tx , who , id , name ) )?;
		Ok( Json::Null )
	}

	pub( super ) fn delete_group( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let ( id , who ) = ( read_id( input , "id" )? , ( reach.account , self.is_admin( reach )? ) );
		instance.database.update( |tx| {
			lists::delete_group( tx , who , id , trusted_now() , |collection , doc| {
				let meta = tx.get::<Meta>( DOC_META , &doc_place( collection , doc ) )?;
				Ok( meta.is_some_and( |meta| !meta.is_gone_for_good() ) )
			})
		})?;
		self.people.end_lost( instance.id )?;
		Ok( Json::Null )
	}

	/// Finds people and groups of the instance by a part of their names, or gives those with some
	/// UUIDs. People who were removed still have a name for whatever they left.
	pub( super ) fn find_people( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let ids = input.optional_texts( "ids" )?;
		let text = input.optional_text( "text" )?.unwrap_or_default().trim().to_lowercase();
		if ids.as_ref().is_some_and( |ids| ids.len() > MOST_LISTS ) {
			return Err( Failure::bad_input( "ids" , "ids can have 500 at most." ).into() );
		}
		let fits = |id: &str , name: &str| match &ids {
			Some( ids ) => ids.iter().any( |one| one == id ) ,
			None => name.to_lowercase().contains( &text ) ,
		};
		let mut found: Vec<( String , Json )> = Vec::new();
		let mut hidden = self.people.hidden_from( reach.account )?;
		if ids.is_some() && !hidden.is_empty() {
			// Whoever is on the same list has a name there.
			let met = instance.database.view( |tx| lists::met_by( tx , reach.account ) )?;
			hidden.retain( |id| !met.contains( id ) );
		}
		for one in self.people.others_in( instance.id , ids.is_some() )? {
			if !hidden.contains( &one.id ) && fits( &one.id.to_string() , &one.name ) {
				let shown = Json::object( [
					( "kind" , "person".into() ) ,
					( "id" , one.id.into() ) ,
					( "name" , one.name.as_str().into() ) ,
					( "is_viewer" , ( one.role == Role::Viewer ).into() ) ,
					( "is_gone" , one.is_gone.into() ) ,
				]);
				found.push( ( one.name.to_lowercase() , shown ) );
			}
		}
		let ( groups , joined ) = instance.database.view( |tx| {
			Ok( ( lists::groups_of( &Sight::new( tx , reach.account ) , false )? , lists::joined( tx )? ) )
		})?;
		for group in groups {
			// One that is a part of another one still has a name, but nobody finds it by that.
			if ids.is_none() && group_id( &group ).is_some_and( |id| joined.contains_key( &id ) ) {
				continue;
			}
			let Json::Object( group ) = group else { continue };
			let text = |name: &str| match group.get( name ) {
				Some( Json::Text( text ) ) => text.clone() ,
				_ => String::new() ,
			};
			let ( id , name ) = ( text( "id" ) , text( "name" ) );
			if fits( &id , &name ) {
				let is_everyone = group.get( "is_everyone" ).cloned().unwrap_or( Json::Null );
				let shown = Json::object( [
					( "kind" , "group".into() ) ,
					( "id" , id.into() ) ,
					( "name" , name.as_str().into() ) ,
					( "is_everyone" , is_everyone ) ,
				]);
				found.push( ( name.to_lowercase() , shown ) );
			}
		}
		found.sort_by( |( one , _ ) , ( other , _ )| one.cmp( other ) );
		let most = if ids.is_some() { usize::MAX } else { MOST_FOUND };
		let items = found.into_iter().map( |( _ , shown )| shown ).take( most ).collect();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}
}

fn group_id( group: &Json ) -> Option<Uuid> {
	let Json::Object( group ) = group else { return None };
	let Some( Json::Text( id ) ) = group.get( "id" ) else { return None };
	id.parse().ok()
}

pub( super ) fn read_id( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a UUID in lowercase." ) );
	input.text( name )?.parse().map_err( wrong )
}

impl Writer<'_> {
	/// Saves a doc as it is under another list, or under none.
	pub( super ) fn put_under(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		old: &Meta ,
		list: Option<Under> ,
	) -> Result<Object> {
		let key = super::doc_key( self.instance , doc , old )?;
		let ( data , _held ) = super::read_data( self.tx , self.instance , collection.id , doc , old )?;
		self.take_room( write_object( &data ).len() as u64 )?;
		let mut meta = self.next_meta( collection , old , false );
		meta.list = list;
		let noted = self.noted( collection , How::Whole , &data , &data );
		self.put( collection , ( doc , &key ) , Some( old ) , meta , &data , noted )
	}
}
