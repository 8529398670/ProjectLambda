//! The one connector for everything: which accounts and apps there are, and looking after the host
//! if that was ticked.

use std::collections::{ BTreeMap , BTreeSet };

use super::asking::{ Asking , Place };
use super::tools::{ Does , Effect , Tool , answer , call , describe , doc_tools , json , text_in , with };
use crate::api_keys::claude::{ Account , App , Reachable };
use crate::encryption::short_hash;
use crate::json::{ Json , Object };
use crate::schema::Schema;
use crate::wire::{ Access , Failure };
use crate::yaml;

#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) enum HostTool {
	Accounts ,
	Apps ,
	AboutApp ,
	Call ,
	People ,
	Logs ,
	Attention ,
	Settings ,
	ChangeSettings ,
}

/// How many lines of the logs come if Claude does not say.
const USUAL_LINES: u64 = 100;

const OF_SETTINGS: &str = r#""of":{"type":"string","enum":["app","collection"]},"name":{"type":"string","description":"The slug of the app, or the name of the collection."},"instance":{"type":"string","description":"The name of the instance that a collection is in, if there are several."}"#;

fn object( properties: &str , required: &str ) -> Json {
	json( &format!(
		r#"{{"type":"object","properties":{{{properties}}},"required":[{required}],"additionalProperties":false}}"#
	))
}

/// A choice of names, each with what it means.
fn choice<'a>( all: impl Iterator<Item = ( String , &'a str )> , what: &str ) -> Json {
	let all: BTreeMap<String , &str> = all.collect();
	let told: Vec<_> = all.iter().map( |( one , means )| format!( "{one} is {means}" ) ).collect();
	let names = all.keys().map( |one| one.as_str().into() ).collect();
	Json::object( [
		( "type" , "string".into() ) ,
		( "enum" , Json::List( names ) ) ,
		( "description" , format!( "{what}: {}." , told.join( ", " ) ).into() ) ,
	])
}

fn shown( all: impl Iterator<Item = Json> ) -> Vec<Json> {
	answer( &Json::object( [ ( "items" , Json::List( all.collect() ) ) ] ) )
}

impl Reachable {
	pub( super ) fn about_everything( &self , about_data: &str ) -> String {
		let start = "These tools use the apps on the person's own host. Start with list_apps. Before you use the docs of an app for the first time, ask about_app: it says what its collections hold and which lambdas it has.";
		let owner = if self.as_owner {
			"\n\nThe person is the owner of the host and lets you look after it. Before you change a setting, say what will be different and wait for a yes."
		} else {
			""
		};
		format!( "{start}{owner}\n\n{about_data}" )
	}

	/// The account and the app that a tool names. Both are taken out of its input.
	pub( super ) fn place_in( &self , input: &mut Object ) -> Result<( Place , &App ) , Failure> {
		let mut take = |name: &str| match input.remove( name ) {
			Some( Json::Text( text ) ) => Some( text ) ,
			_ => None ,
		};
		let account = self.account( take( "account" ).as_deref() )?;
		let slug = take( "app" ).unwrap_or_default();
		let app = account.apps.iter().find( |app| app.slug == slug ).ok_or_else( || {
			let all: Vec<_> = account.apps.iter().map( |app| app.slug.clone() ).collect();
			let message = format!( "The account {} has no such app." , account.name );
			Failure::bad_input( "app" , &message ).with( "apps" , all )
		})?;
		// Another app can have more, and this says which collections are of this one.
		if let Some( Json::Text( collection ) ) = input.get( "collection" )
			&& !app.collections.contains_key( collection )
		{
			let all: Vec<_> = app.collections.keys().cloned().collect();
			let message = format!( "The app {} has no such collection." , app.slug );
			return Err( Failure::bad_input( "collection" , &message ).with( "collections" , all ) );
		}
		Ok( ( Place { account: account.id , app: app.id } , app ) )
	}

	fn account( &self , wanted: Option<&str> ) -> Result<&Account , Failure> {
		match ( wanted , &self.accounts[ .. ] ) {
			( None , [ only ] ) => Ok( only ) ,
			( Some( wanted ) , all ) => {
				let found = all.iter().find( |one| one.id.to_string() == wanted );
				found.ok_or_else( || Failure::bad_input( "account" , "There is no such account." ) )
			}
			_ => {
				Err( Failure::bad_input( "account" , "Say which account. list_accounts has them." ) )
			}
		}
	}

	pub( super ) fn tools_for_everything( &self ) -> Vec<Tool> {
		let mut tools = Vec::new();
		let mut add = |does , ( name , title ): ( &str , &str ) , description: &str , effect , input| {
			tools.push( Tool {
				name: name.to_owned() ,
				title: title.to_owned() ,
				description: description.to_owned() ,
				input ,
				effect ,
				does: Does::Host( does ) ,
			});
		};
		let accounts = self.accounts.iter().map( |one| ( one.id.to_string() , one.name.as_str() ) );
		let accounts = choice( accounts , "The ID of the account" );
		let has_many = self.accounts.len() > 1;
		let apps: Vec<&App> = self.accounts.iter().flat_map( |account| &account.apps ).collect();
		let slugs = apps.iter().map( |app| ( app.slug.clone() , app.name.as_str() ) );
		let slugs = choice( slugs , "The app" );
		let nothing = || object( "" , "" );
		let in_account = |schema: Json , is_needed: bool| {
			if has_many { with( schema , "account" , accounts.clone() , is_needed ) } else { schema }
		};
		let in_app = |schema: Json| in_account( with( schema , "app" , slugs.clone() , true ) , true );
		add(
			HostTool::Accounts ,
			( "list_accounts" , "List accounts" ) ,
			"The accounts that the person lets you use. The same app can have other docs in each." ,
			Effect::Reads ,
			nothing() ,
		);
		add(
			HostTool::Apps ,
			( "list_apps" , "List apps" ) ,
			"The apps that you can use, with what each is for." ,
			Effect::Reads ,
			in_account( nothing() , false ) ,
		);
		if !apps.is_empty() {
			add(
				HostTool::AboutApp ,
				( "about_app" , "About an app" ) ,
				"What the collections of an app hold, and what its lambdas do, take and give." ,
				Effect::Reads ,
				in_app( nothing() ) ,
			);
		}
		let has_lambdas = apps.iter().any( |app| !app.lambdas.is_empty() );
		if has_lambdas {
			add(
				HostTool::Call ,
				( "call_lambda" , "Call a lambda" ) ,
				"Lets an app do one of the things that about_app says it can." ,
				Effect::Any ,
				in_app( object(
					r#""lambda":{"type":"string","description":"The name that about_app gives."},"input":{"type":"object","description":"As its input says."}"# ,
					"\"lambda\"" ,
				)) ,
			);
		}
		if self.as_owner {
			add(
				HostTool::People ,
				( "list_people" , "List people" ) ,
				"Everybody with an account on this host, by instance, with their roles and when they last used it." ,
				Effect::Reads ,
				nothing() ,
			);
			add(
				HostTool::Logs ,
				( "read_logs" , "Read the logs" ) ,
				"Lines that pages and lambdas wrote to the logs, the newest first. If next is not empty there are older ones: ask again with it as cursor." ,
				Effect::Reads ,
				object(
					r#""piece":{"type":"string","description":"Only of this page or lambda, such as tools/lambdas/add-card."},"level":{"type":"string","enum":["debug","info","warn","error"]},"text":{"type":"string","description":"Only lines with this in them."},"since":{"type":"string","description":"A time such as 2026-12-28T09:00:00Z."},"until":{"type":"string","description":"The same."},"limit":{"type":"integer","minimum":1,"maximum":500},"cursor":{"type":"string"}"# ,
					"" ,
				) ,
			);
			add(
				HostTool::Attention ,
				( "needs_attention" , "What needs attention" ) ,
				"Everything on the host that is wrong or will be soon, such as a failed backup or a full disk." ,
				Effect::Reads ,
				nothing() ,
			);
			add(
				HostTool::Settings ,
				( "read_settings" , "Read settings" ) ,
				"Without a name it lists the apps or collections. With one it gives its settings as YAML, and the version that change_settings needs." ,
				Effect::Reads ,
				object( OF_SETTINGS , "\"of\"" ) ,
			);
			add(
				HostTool::ChangeSettings ,
				( "change_settings" , "Change settings" ) ,
				"Saves new settings of an app or a collection that is there: how it looks, and how it keeps things. Whatever decides who reaches what is only for the person, so leave that as it is. If something is wrong with them it says what, and nothing changes." ,
				Effect::Changes ,
				object(
					&format!(
						r#"{OF_SETTINGS},"version":{{"type":"string","description":"From read_settings, so that nothing gets lost that somebody changed since."}},"text":{{"type":"string","description":"The whole new YAML."}}"#
					) ,
					"\"of\",\"name\",\"version\",\"text\"" ,
				) ,
			);
		}
		let mut collections = BTreeMap::<&str , Access>::new();
		for ( name , access ) in apps.iter().flat_map( |app| &app.collections ) {
			let had = collections.entry( name ).or_insert( *access );
			*had = ( *had ).max( *access );
		}
		let docs = doc_tools( &collections , has_lambdas ).into_iter();
		tools.extend( docs.map( |tool| Tool { input: in_app( tool.input ) , ..tool } ) );
		tools
	}

	pub( super ) async fn use_host(
		&self ,
		asking: &Asking ,
		does: HostTool ,
		mut input: Object ,
	) -> Result<Vec<Json> , Failure> {
		match does {
			HostTool::Accounts => Ok( shown( self.accounts.iter().map( |one| {
				Json::object( [
					( "id" , one.id.into() ) ,
					( "name" , one.name.as_str().into() ) ,
					( "instance" , one.instance.as_str().into() ) ,
				])
			}))) ,
			HostTool::Apps => {
				let wanted = match text_in( &input , "account" ) {
					Some( wanted ) => Some( self.account( Some( wanted ) )?.id ) ,
					None => None ,
				};
				let mut found = BTreeMap::<&str , ( &App , Vec<Json> )>::new();
				for account in
					self.accounts.iter().filter( |one| wanted.is_none_or( |id| one.id == id ) )
				{
					for app in &account.apps {
						found.entry( &app.slug )
							.or_insert( ( app , Vec::new() ) )
							.1
							.push( account.id.into() );
					}
				}
				Ok( shown( found.into_values().map( |( app , accounts )| {
					Json::object( [
						( "app" , app.slug.as_str().into() ) ,
						( "name" , app.name.as_str().into() ) ,
						( "description" , app.description.clone().into() ) ,
						( "accounts" , Json::List( accounts ) ) ,
					])
				})))
			}
			HostTool::AboutApp => {
				let ( _ , app ) = self.place_in( &mut input )?;
				Ok( answer( &about( app ) ) )
			}
			HostTool::Call => {
				let ( place , app ) = self.place_in( &mut input )?;
				let wanted = text_in( &input , "lambda" ).unwrap_or_default();
				if !app.lambdas.contains_key( wanted ) {
					let all: Vec<_> = app.lambdas.keys().cloned().collect();
					let message = format!( "The app {} has no such lambda." , app.slug );
					return Err( Failure::bad_input( "lambda" , &message ).with( "lambdas" , all ) );
				}
				let given = input.get( "input" ).cloned().unwrap_or_else( || Json::object( [] ) );
				call( asking , place , wanted , given ).await
			}
			// The host asks again whether the key can do any of these.
			HostTool::People => list_people( asking ).await ,
			HostTool::Logs => read_logs( asking , input ).await ,
			HostTool::Attention => {
				let found = asking.ask( None , "attention.list" , Json::object( [] ) ).await?;
				Ok( answer( &found ) )
			}
			HostTool::Settings => {
				let all = Settings::all( asking , &input ).await?;
				if !input.contains_key( "name" ) {
					let names = all.into_iter().map( |one| {
						Json::object( [
							( "name" , one.name.into() ) ,
							( "instance" , one.instance.into() ) ,
						])
					});
					return Ok( shown( names ) );
				}
				let one = Settings::only( all )?;
				Ok( answer( &Json::object( [
					( "version" , one.version().into() ) ,
					( "text" , one.text.into() ) ,
				])))
			}
			HostTool::ChangeSettings => change_settings( asking , &input ).await ,
		}
	}
}

fn about( app: &App ) -> Json {
	let can = |access: &Access| match access {
		Access::Add => "add to" ,
		Access::Read => "read" ,
		Access::Write => "read and change" ,
	};
	let collections =
		app.collections.iter().map( |( name , access )| ( name.clone() , can( access ).into() ) );
	let lambdas = app.lambdas.iter().map( |( name , lambda )| {
		Json::object( [
			( "name" , name.as_str().into() ) ,
			( "description" , describe( lambda ).into() ) ,
			( "input" , lambda.input.as_ref().map( Schema::to_json ).cloned().unwrap_or( Json::Null ) ) ,
		])
	});
	let guide = if app.guide.is_empty() {
		"Nothing here says what its collections hold. Look at a few docs of each before you change any."
	} else {
		&app.guide
	};
	Json::object( [
		( "name" , app.name.as_str().into() ) ,
		( "description" , app.description.clone().into() ) ,
		( "guide" , guide.into() ) ,
		( "collections" , Json::Object( collections.collect() ) ) ,
		( "lambdas" , Json::List( lambdas.collect() ) ) ,
	])
}

fn items( value: Json ) -> Vec<Object> {
	let Json::Object( mut value ) = value else { return Vec::new() };
	let Some( Json::List( list ) ) = value.remove( "items" ) else { return Vec::new() };
	let objects = list.into_iter().filter_map( |one| match one {
		Json::Object( one ) => Some( one ) ,
		_ => None ,
	});
	objects.collect()
}

/// Leaves only these fields.
fn only( mut object: Object , names: &[ &str ] ) -> Json {
	object.retain( |name , _| names.contains( &name.as_str() ) );
	Json::Object( object )
}

async fn list_people( asking: &Asking ) -> Result<Vec<Json> , Failure> {
	let mut found = Vec::new();
	for instance in items( asking.ask( None , "instances.all" , Json::object( [] ) ).await? ) {
		let id = instance.get( "id" ).cloned().unwrap_or( Json::Null );
		let input = Json::object( [ ( "instance" , id ) ] );
		let people = items( asking.ask( None , "members.list" , input ).await? ).into_iter();
		let shows = [ "name" , "role" , "ends" , "is_over" , "used_at" , "is_owner" , "is_service" ];
		let people = people.map( |one| only( one , &shows ) ).collect();
		found.push( Json::object( [
			( "instance" , instance.get( "name" ).cloned().unwrap_or( Json::Null ) ) ,
			( "people" , Json::List( people ) ) ,
		]));
	}
	Ok( shown( found.into_iter() ) )
}

async fn read_logs( asking: &Asking , mut input: Object ) -> Result<Vec<Json> , Failure> {
	if let Some( wanted ) = text_in( &input , "piece" ).map( str::to_owned ) {
		let Json::Object( mut all ) = asking.ask( None , "logs.sources" , Json::object( [] ) ).await?
		else {
			return Err( Failure::host_failed() );
		};
		let pieces = items( Json::object( [ ( "items" , all.remove( "pieces" ).unwrap_or( Json::Null ) ) ] ) );
		let found = pieces.into_iter().find( |one| text_in( one , "name" ) == Some( &wanted ) );
		let id = found
			.and_then( |mut one| one.remove( "id" ) )
			.ok_or_else( || Failure::bad_input( "piece" , "There is no such page or lambda." ) )?;
		input.insert( "piece".to_owned() , id );
	}
	input.entry( "limit".to_owned() ).or_insert_with( || USUAL_LINES.into() );
	let found = asking.ask( None , "logs.read" , Json::Object( input ) ).await?;
	Ok( answer( &found ) )
}

/// The settings of one app or collection.
struct Settings {
	id: String ,
	name: String ,
	/// The name and the ID of its instance, for a collection.
	instance: Option<String> ,
	instance_id: Option<Json> ,
	text: String ,
}

impl Settings {
	/// Stands for exactly this text.
	fn version( &self ) -> String {
		short_hash( &self.text ).to_string()
	}

	/// Those that an input names, or all of the kind if it names none.
	async fn all( asking: &Asking , input: &Object ) -> Result<Vec<Self> , Failure> {
		let is_app = text_in( input , "of" ) == Some( "app" );
		let verb = if is_app { "apps.all" } else { "collections.all" };
		let found = items( asking.ask( None , verb , Json::object( [] ) ).await? ).into_iter();
		let read = |one: Object| {
			let text = |name: &str| text_in( &one , name ).unwrap_or_default().to_owned();
			let ( instance , instance_id ) = match one.get( "instance" ) {
				Some( Json::Object( instance ) ) => {
					( text_in( instance , "name" ).map( str::to_owned ) , instance.get( "id" ).cloned() )
				}
				_ => ( None , None ) ,
			};
			Self {
				id: text( "id" ) ,
				name: text( if is_app { "slug" } else { "name" } ) ,
				instance ,
				instance_id ,
				text: text( "text" ) ,
			}
		};
		let named = |name: &str , own: Option<&str>| {
			text_in( input , name ).is_none_or( |wanted| own.is_none_or( |own| own == wanted ) )
		};
		let fits = |one: &Self| {
			named( "name" , Some( &one.name ) ) && named( "instance" , one.instance.as_deref() )
		};
		Ok( found.map( read ).filter( fits ).collect() )
	}

	fn only( mut all: Vec<Self> ) -> Result<Self , Failure> {
		if all.len() > 1 {
			let several: BTreeSet<_> =
				all.iter().filter_map( |one| one.instance.clone() ).collect();
			let message = "There are several with that name, so say which instance.";
			let several: Vec<_> = several.into_iter().collect();
			return Err( Failure::bad_input( "instance" , message ).with( "instances" , several ) );
		}
		all.pop().ok_or_else( || Failure::bad_input( "name" , "There is nothing with that name." ) )
	}
}

/// The settings that a connector can change. Every other one decides who reaches what, or is new
/// and may do so, and that is for a person: a doc or a web page can talk Claude into anything.
const OPEN_FOR_APPS: &[ &str ] = &[ "name" , "slug" , "icon" , "color" , "description" , "listed" ];
const OPEN_FOR_COLLECTIONS: &[ &str ] = &[
	"indexes" ,
	"name_field" ,
	"offline" ,
	"clash" ,
	"join_saves" ,
	"keep_copies" ,
	"keep_undo" ,
	"keep_trash" ,
];

/// The first setting that is not the same in both and is not open. A text that is no YAML changes
/// nothing, because it cannot be saved.
fn closed_change( old: &str , new: &str , open: &[ &str ] ) -> Option<String> {
	let read = |text: &str| match yaml::parse( text ).map( |node| node.to_json() ) {
		Ok( Json::Object( all ) ) => Some( all ) ,
		_ => None ,
	};
	let new = read( new )?;
	let old = read( old ).unwrap_or_default();
	let mut names = old.keys().chain( new.keys() );
	names.find( |name| !open.contains( &name.as_str() ) && old.get( *name ) != new.get( *name ) ).cloned()
}

async fn change_settings( asking: &Asking , input: &Object ) -> Result<Vec<Json> , Failure> {
	let now = Settings::only( Settings::all( asking , input ).await? )?;
	if text_in( input , "version" ) != Some( &now.version() ) {
		let message = "These settings were changed since you read them. Read them again.";
		return Err( Failure::bad_input( "version" , message ) );
	}
	let verb = if text_in( input , "of" ) == Some( "app" ) { "apps.save" } else { "collections.save" };
	let text = text_in( input , "text" ).unwrap_or_default();
	let open = if verb == "apps.save" { OPEN_FOR_APPS } else { OPEN_FOR_COLLECTIONS };
	if let Some( name ) = closed_change( &now.text , text , open ) {
		let message = format!(
			"Only the person can change {name}, in the settings. You can change these: {}." ,
			open.join( ", " )
		);
		return Err( Failure::not_allowed( &message ) );
	}
	let input = Json::object( [
		( "id" , now.id.into() ) ,
		( "base" , now.text.into() ) ,
		( "text" , text.into() ) ,
		( "instance" , now.instance_id.unwrap_or( Json::Null ) ) ,
	]);
	match asking.ask( None , verb , input ).await {
		// What cannot be undone is for a person.
		Err( failure ) if failure.code == "not_sure" => {
			let message =
				format!( "{} Only the person can do that, in the settings." , failure.message );
			Err( Failure::not_allowed( &message ) )
		}
		other => Ok( answer( &other? ) ) ,
	}
}
