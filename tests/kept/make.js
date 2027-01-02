// Makes a data folder for tests/kept.js, with the program and the shell of one version:
//
//   node tests/kept/make.js <folder with the source of that version, built> <name>
//
// Everything in it is made up here, its keys too. A folder that is there is never made again,
// because it has to be as that version wrote it.
import { execFileSync } from "node:child_process";
import { access , appendFile , readFile , readdir , writeFile } from "node:fs/promises";
import path from "node:path";
import { tell } from "./bell.js";
import { letIn , lookAtClients } from "./clients.js";
import { look , lookAsOther , lookAtPeople , newestSteps , stateOf } from "./look.js";
import { link } from "./linked.js";
import { merge } from "./merged.js";
import { mirror } from "./mirrored.js";
import { move , settle } from "./moved.js";
import { makeSafer , PIN } from "./safer.js";
import { grant , makeKeys } from "./scripts.js";
import { publish } from "./sites.js";
import { lookAtSchedules , plan , receive } from "./schedules.js";
import { write } from "./written.js";

const [ tree , name ] = process.argv.slice( 2 );
if ( !tree || !name ) throw new Error( "give the folder of a version, and a name" );
const archive = path.join( import.meta.dirname , `${name}.tar.gz` );
if ( await access( archive ).then( () => true , () => false ) ) throw new Error( `${archive} is there already` );
const { TestHost } = await import( path.resolve( tree , "tests/browser/host.js" ) );
const { Client } = await import( path.resolve( tree , "tests/browser/client.js" ) );

const host = await TestHost.start( { hasBackups: false , hasServices: true , signingIn: "{passwords: true}" } );
const { client } = host;
const steps = [];

// enter signs in a second device that opens docs, as sign_in.js does with a link.
async function enter() {
	const second = await Client.open( host.address , `http://127.0.0.1:${host.port}` );
	const parts = new URLSearchParams( ( await client.link() ).split( "#" )[ 1 ] );
	const [ link , key ] = [ parts.get( "link" ) , parts.get( "key" ) ];
	second.Transport.expect( parts.get( "host" ) );
	const used = await second.Transport.send( "links.use" , { link , device: await second.Device.make() } );
	await second.Device.keep( second.Transport.hostKey() );
	await second.Owner.enterWithLink( link.split( "." )[ 1 ] , key , used.owner_key );
	return second;
}

// keep makes the host keep everything for ten years, because this is opened for a long time.
async function keep() {
	await host.halt();
	const files = ( await readdir( host.folder , { recursive: true } ) ).filter( ( file ) => /collections\/[^/]+\/config\.yaml$/.test( file ) );
	for ( const file of files ) await appendFile( path.join( host.folder , file ) , "\nkeep_copies: {all: 3650d, daily: 3650d}\nkeep_undo: 3650d\nkeep_trash: 3650d\n" );
	// A key for Claude would end without use.
	await appendFile( path.join( host.folder , "config/config.yaml" ) , "\napi_keys: {unused: 3650d}\nnotifications: {keep: 3650d}\n" );
	await host.relaunch();
}

const blob = ( text , times = 1 ) => new File( [ text.repeat( times ) ] , "First name.txt" , { type: "text/plain" } );

// use makes docs of one mode with all that a doc can have.
async function use( page , second , mode ) {
	const doc = ( verb , input , from = client ) => from.doc( page , verb , { collection: "cards" , ...input } );
	for ( const each of [ "one" , "two" , "gone" , "back" ] ) await doc( "docs.create" , { id: `${mode}-${each}` , data: { title: `${mode} ${each}` , n: 1 , list: [ 1 , "two" , null ] , deep: { on: true , size: 1.5 } } } );
	await doc( "docs.create" , { id: `${mode}-timed` , data: { title: `${mode} timed` } , delete_at: new Date( Date.now() + 9 * 365 * 24 * 60 * 60 * 1000 ).toISOString() } );
	const id = `${mode}-one`;
	await doc( "docs.set" , { id , fields: { title: `${mode} changed` , "/deep/on": false } } );
	await doc( "docs.add_to_number" , { id , field: "n" , by: 41 } );
	await doc( "docs.add_to_list" , { id , field: "list" , items: [ { more: "ä" } ] } );
	// Deleting keeps the state from before, and so does going back.
	for ( const verb of [ "docs.delete" , "docs.restore" ] ) await doc( verb , { id: `${mode}-back` } );
	await doc( "docs.set" , { id: `${mode}-back` , fields: { title: `${mode} later` } } );
	await doc( "docs.go_back" , { id: `${mode}-back` , revision: 1 } );
	await doc( "docs.delete" , { id: `${mode}-gone` } );

	const file = await doc( "files.put" , { doc: id , file: blob( `${mode} contents ` , 20_000 ) , copies: { small: blob( `${mode} small` ) } } );
	await doc( "files.rename" , { file: file.id , name: `${mode} second name.txt` } );
	const thrown = await doc( "files.put" , { doc: id , file: blob( `${mode} thrown away` ) } );
	await doc( "files.delete" , { file: thrown.id } );

	const cards = [ { collection: "cards" , change: true , create: true } ];
	const request = ( verb , input ) => ( { verb , input: { collection: "cards" , ...input } } );
	const called = await client.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/docs" , input: { requests: [ request( "docs.set" , { id: `${mode}-two` , fields: { by: "a lambda" } } ) , request( "docs.create" , { id: `${mode}-made` , data: { title: `${mode} made` } } ) ] } , docs: cards } } );
	if ( called.error || called.result.answers.some( ( { error } ) => error ) ) throw new Error( JSON.stringify( called ) );
	const started = await client.answer( page , { verb: "lambdas.start" , input: { lambda: "lambdas/worker" , input: { steps: [ { say: `${mode} said` } , { verb: "run.save" , input: { note: `${mode} note` } } , { verb: "docs.get" , input: { collection: "cards" , id } } ] } , docs: cards } } );
	if ( started.error ) throw new Error( started.error.message );
	await client.follow( page , started.job );

	// The other device changes it too.
	const other = await second.page( "/test" );
	await second.doc( other , "docs.set" , { collection: "cards" , id , fields: { from: "the second device" } } );
	await doc( "docs.get" , { id } );
}

// change does something as one step that can be undone, and keeps how it was before that.
async function change( page , verb , input , label ) {
	steps.push( await stateOf( client , page ) );
	const { error } = await client.answer( page , { verb , input: { collection: "cards" , ...input } , label } );
	if ( error ) throw new Error( error.message );
}

// addAccounts makes another account at home, and one in an instance that has all of the first one's
// settings. Each has docs of its own.
async function addAccounts() {
	const { items: [ home ] } = await client.send( "instances.all" , {} );
	const wanted = { apps: home.apps.map( ( { id } ) => id ) , collections: home.collections };
	const { instance: lab } = await client.send( "instances.make" , { name: "Lab" , from: home.id , ...wanted } );
	const accounts = [ await client.addAccount( home.id , "Play" ) , await client.addAccount( lab.id , "In the lab" , "admin" ) ];
	for ( const [ at , account ] of accounts.entries() ) {
		const page = await client.page( "/test" , account );
		for ( const id of [ "stays" , "goes" ] ) await client.doc( page , "docs.create" , { collection: "cards" , id: `${id}-${at}` , data: { title: `${id} ${at}` } } );
		await client.doc( page , "docs.delete" , { collection: "cards" , id: `goes-${at}` } );
		await client.doc( page , "files.put" , { collection: "cards" , doc: `stays-${at}` , file: blob( `contents ${at}` ) } );
	}
	return accounts;
}

async function join( link , name , pin ) {
	const other = await Client.open( host.address , `http://127.0.0.1:${host.port}` );
	await other.Joining.ask( Object.fromEntries( new URLSearchParams( link.split( "#" )[ 1 ] ) ) );
	await other.Joining.join( name , pin );
	return other;
}

// manage does what admins do with people. Somebody comes with a group link and is removed, and one
// of their docs waits for somebody.
async function manage( account , groups ) {
	const { items: [ { id , instance } ] } = await client.send( "accounts.list" );
	const gone = await join( ( await client.Letting.invite( id , "user" , { places: 3 , days: 365 } ) ).link , "Kim" );
	const { items: [ { id: left } ] } = await gone.send( "accounts.list" );
	await gone.doc( await gone.page( "/test" , left ) , "docs.create" , { collection: "cards" , id: "of-kim" , data: { title: "Left behind" } } );
	gone.Connection.end( gone.Connection.current );
	await client.send( "members.remove" , { account: left } );
	await client.send( "members.set_end" , { account , ends: "2090-01-31" } );
	await client.send( "members.set_limits" , { account , limits: { requests: 500 } } );
	await client.send( "instances.set_limits" , { instance: instance.id , limits: { running: 9 } } );
	const { items: apps } = await client.send( "app_rights.list" , { instance: instance.id } );
	await client.send( "app_rights.save" , { instance: instance.id , app: apps[ 0 ].id , is_limited: true , people: [] , groups , off: [] } );
	// One change of several people that can be undone, and somebody who is in one more instance without
	// keys there. Robin moves away afterwards, so nothing of them can go back.
	const { items: members } = await client.send( "members.list" , { instance: instance.id } );
	const input = { accounts: members.filter( ( { role , name } ) => role === "user" && name !== "Robin" ).map( ( { id } ) => id ) , change: { what: "limits" , limits: { requests: 400 } } };
	const { hash } = await client.send( "everyone.preview" , input );
	const { count: changed } = await client.send( "everyone.do" , { ...input , hash } );
	const { items: all } = await client.send( "instances.all" , {} );
	await client.send( "everyone.add" , { account , instance: all.find( ( { name } ) => name === "Lab" ).id , role: "user" } );
	return { instance: instance.id , changed , seen: await lookAtPeople( client , instance.id ) };
}

// addSafer lets somebody join with a group link, who then has every way to sign in without one.
async function addSafer() {
	const { items: [ { id } ] } = await client.send( "accounts.list" );
	const { link } = await client.Letting.invite( id , "user" , { places: 2 , days: 365 } );
	const one = await join( link , "Lee" , PIN );
	const safer = await makeSafer( one , host.address , "Lee" , Object.fromEntries( new URLSearchParams( link.split( "#" )[ 1 ] ) ) );
	one.Connection.end( one.Connection.current );
	return safer;
}

// addOther lets somebody join with an invite of the owner, who then vouches for them.
async function addOther() {
	const { items: [ { id } ] } = await client.send( "accounts.list" );
	const other = await join( ( await client.Letting.invite( id ) ).link , "Alex" );
	const { items: [ { id: account } ] } = await other.send( "accounts.list" );
	const page = await other.page( "/test" , account );
	await other.doc( page , "docs.create" , { collection: "cards" , id: "first" , data: { title: "Of Alex" } } );
	const recovery = globalThis.crypto.getRandomValues( new Uint8Array( 32 ) );
	await other.Owner.replaceRecovery( recovery );
	// New keys, so that the doc above has an older one.
	await other.Owner.renew( undefined , [] , true );
	await other.doc( await other.page( "/test" , account ) , "docs.create" , { collection: "cards" , id: "second" , data: { title: "With new keys" } } );
	await other.doc( await other.page( "/test" , account ) , "files.put" , { collection: "cards" , doc: "second" , file: blob( "a file of Alex" ) } );
	other.Connection.end( other.Connection.current );
	const wrong = await client.Letting.vouch();
	if ( wrong.length > 0 ) throw new Error( "the keys of Alex are not theirs" );
	return { recovery: Buffer.from( recovery ).toString( "base64" ) , account };
}

// lend gives somebody else docs of one mode: some through a group, and one by itself.
async function lend( account , mode ) {
	const page = await client.page( "/test" );
	const doc = ( verb , input ) => client.doc( page , verb , { collection: "cards" , ...input } );
	const group = await client.Sharing.makeGroup( page , { name: `Those of ${mode}` , members: [ { account , can: "change" } ] } );
	const id = `${mode}-shared`;
	await doc( "docs.create" , { id , data: { title: `${mode} in a group` , list: [] } , group: group.id } );
	await doc( "docs.set" , { id , fields: { title: `${mode} in a group still` } } );
	await doc( "files.put" , { doc: id , file: blob( `${mode} shared file` ) } );
	await doc( "docs.create" , { id: `${mode}-added` , data: { title: `${mode} to add to` , list: [] } , group: group.id , others_can: "add" } );
	await doc( "docs.create" , { id: `${mode}-lent` , data: { title: `${mode} lent` } } );
	await client.Sharing.share( page , client.Docs.collection( page , { collection: "cards" } , true ) , `${mode}-lent` , { with: [ { account , can: "read" } ] } , {} );
	// Links for people with no account, for the group and for a drop box.
	await client.Links.make( page , { group: group.id , collections: [ "cards" ] , view: "/" } , { action_id: globalThis.crypto.randomUUID() } , "" , true );
	const on = { collection: "cards" , doc: `${mode}-lent` };
	const { id: box } = await client.Links.makeBox( page , { ...on , most: 9 } , { action_id: globalThis.crypto.randomUUID() } );
	await client.Links.make( page , { ...on , box , view: "/" } , { action_id: globalThis.crypto.randomUUID() } , "" , true );
	await client.Links.add( page , { ...on , box , data: `${mode} entry` } , {} , globalThis.crypto.randomUUID() );
	return group.id;
}

try {
	await keep();
	const second = await enter();
	const accounts = await addAccounts();
	await client.send( "shortcuts.save" , { id: "search" , keys: "Mod+Shift+KeyY" } );
	await use( await client.page( "/test" ) , second , "sealed" );
	// Everyone gets new keys, so some docs have an older one, and others are moved to the newest.
	const recovery = globalThis.crypto.getRandomValues( new Uint8Array( 32 ) );
	await client.Owner.replaceRecovery( recovery );
	client.recovery = recovery;
	await client.doc( await client.page( "/test" ) , "docs.set" , { collection: "cards" , id: "sealed-one" , fields: { key: "a new one" } } );
	const granted = await grant( client , host.address , await client.page( "/test" ) );
	const other = await addOther();
	const groups = [ await lend( other.account , "sealed" ) ];
	const leaving = await settle( host );
	const merged = await merge( host );
	const linked = await link( host );
	const mirrored = await mirror( client );
	await host.change( "encryption: end-to-end" , "encryption: host-readable" );
	second.Connection.end( second.Connection.current );
	await client.allow( "/test" );
	const page = await client.page( "/test" );
	await use( page , second , "readable" );
	groups.push( await lend( other.account , "readable" ) );
	// The host opens the owner's docs by itself, and nobody else's, and a lambda changes one so.
	const { people: named } = await client.send( "security.read" );
	const own = named.filter( ( { name } ) => [ "Sam" , "Play" , "In the lab" ].includes( name ) );
	await client.pick( { host: { level: "balanced" } , people: own.map( ( { id } ) => ( { id , level: "convenient" } ) ) } );
	if ( !await client.give( await client.page( "/test" ) ) ) throw new Error( "the host did not get the keys" );
	const request = ( verb , input ) => ( { verb , input: { collection: "cards" , ...input } } );
	const alone = await client.answer( page , { verb: "lambdas.call" , input: { lambda: "lambdas/docs" , input: { requests: [ request( "docs.set" , { id: "sealed-one" , fields: { alone: true } } ) , request( "docs.create" , { id: "sealed-alone" , data: { title: "made alone" } } ) ] } } } );
	if ( !alone.result || alone.result.answers.some( ( { error } ) => error ) ) throw new Error( `a lambda did not work alone: ${JSON.stringify( alone )}` );
	// They are steps too, so they come before the newest ones.
	await plan( client , page , page.instance.id );
	for ( const mode of [ "sealed" , "readable" ] ) {
		await change( page , "docs.set" , { id: `${mode}-two` , fields: { title: `${mode} newest` , n: 7 } } , `The ${mode} one` );
		await change( page , "docs.delete" , { id: `${mode}-two` } );
	}
	other.seen = await lookAsOther( await Client.open( host.address , `http://127.0.0.1:${host.port}` ) , other );
	const safer = await addSafer();
	const people = await manage( other.account , groups );
	const scripts = await makeKeys( client , host.address , people.instance , granted );
	const clients = await letIn( host , client );
	const site = await publish( host , client );
	const moved = await move( host , leaving );
	// The site is one of an app that was added after that.
	clients.seen = await lookAtClients( host.address , client , clients.key );
	const byLambda = await write( client );
	// The service account is one of the people too, and the last app counts.
	people.seen = await lookAtPeople( client , people.instance );
	const bell = await tell( client , page );
	const schedules = await lookAtSchedules( client , page.instance.id );
	const incoming = await receive( client , page );
	const seen = await look( client , page , accounts );
	if ( seen.steps.length < newestSteps || seen.devices.length !== 2 ) throw new Error( "something is missing" );
	const kept = { recovery: Buffer.from( client.recovery ).toString( "base64" ) , accounts , other , safer , people , scripts , bell , schedules , incoming , clients , site , moved , merged , linked , mirrored , written: byLambda , seen , steps };
	await host.halt();
	await writeFile( path.join( host.folder , "kept.json" ) , JSON.stringify( kept , null , "\t" ) );
	// Nothing in it says whose computer it was.
	const settings = path.join( host.folder , "config/config.yaml" );
	const written = await readFile( settings , "utf8" );
	await writeFile( settings , written.replaceAll( path.resolve( tree ) , "/source" ) );
	const nobody = [ "--uid" , "0" , "--gid" , "0" , "--uname" , "root" , "--gname" , "root" ];
	execFileSync( "tar" , [ ...nobody , "-czf" , archive , "-C" , host.folder , "config" , "data" , "kept.json" ] , { env: { ...process.env , COPYFILE_DISABLE: "1" } } );
	await writeFile( settings , written );
	await host.launch();
	console.log( `ok     ${archive}` );
} finally {
	await host.stop();
}
