// A browser without a window: the shell's own files, running in Node. What it sends
// is sealed by the same lines that seal it in a browser.
import { readFile } from "node:fs/promises";
import { request } from "node:http";
import { createRequire } from "node:module";
import path from "node:path";
import { Readable } from "node:stream";
import vm from "node:vm";

const shell = path.join( import.meta.dirname , "../../shell" );
const read = ( name ) => readFile( path.join( shell , name ) , "utf8" );

// The library looks for these when it is not in a browser.
Object.assign( globalThis , { self: globalThis , __dirname: "." , require: createRequire( import.meta.url ) } );
for ( const name of [ "vendor/sodium.js" , "js/known_answers.js" , "js/crypto.js" ] ) vm.runInThisContext( await read( name ) );
const Crypt = vm.runInThisContext( "Crypt" );
await Crypt.start();
if ( Crypt.trouble ) throw new Error( `the shell's checks failed: ${Crypt.trouble}` );

const names = [ "device" , "updating" , "connection" , "transport" , "fields" , "query" , "pick" , "picks" , "owner" , "owner_key" , "keys" , "app_keys" , "store" , "lists" , "trust" , "shared" , "back" , "right" , "firsts" , "went" , "called" , "renewing" , "granting" , "copy" , "sides" , "sharing" , "visits" , "sites" , "docs" , "files" , "links" , "stream" , "undo" , "recovery" , "sign_in" , "joining" , "carrying" , "security" , "merge" , "union" , "linked" , "merging" , "turns" , "copies" , "mirrors" ];
const files = await Promise.all( names.map( ( name ) => read( `js/${name}.js` ) ) );
// Each client gets a connection of its own from this.
const load = new Function( "Text" , "navigator" , "fetch" , "location" , `${files.join( "\n" )}\n// Docs asks the page that is open, and there are no screens here.
const Shell = { main: "" , isOwner: true , open: async () => {} };
// Whoever is asked here says yes.
const Ask = { show: async () => true };
const Frame = { ASKED: "asked" };
Updating.heard = () => {};
Joining.holdForm = () => {};
// There is no page here with which lists could get new secrets, or be asked for.
Renewing.renewLists = async () => {};
Granting.before = async () => new Map();
const Live = { did: () => {} };
const Away = { heard: () => {} , isAway: false , isLost: () => false , back: () => {} };
const Reports = { heard: () => {} };
const Maintenance = { CODES: new Set() };
// Nothing waits here: what does not work fails.
const Waiting = {
	keeps: () => false,
	LOOKS: new Set() ,
	isLost: () => false ,
	read: ( page , collection , verb , input , work ) => work() ,
	save: ( page , { changes } , send ) => Docs.inTurn( changes , () => send( null ) ) ,
	untilSaved: async () => {} ,
	forget: async () => {} ,
};
// Nothing is kept here to go on without the host.
const Kept = {
	isClosed: false ,
	ask: ( name , work ) => work() ,
	orElse: ( work ) => work() ,
	people: ( me , ids , work ) => work() ,
	lists: ( me , wanted , work ) => work() ,
};
const SavedPages = { keep: () => {} , forget: async () => {} };
const Removed = { begin: () => {} };
const Past = { inputOf: ( page , verb , input ) => input };
const Page = { send: ( page , request , beside ) => Transport.ask( { ...request , key: page.key } , beside ) , renew: async () => null , current: null , isOpen: () => true , isShown: () => true , addressOf: () => "/" , isView: () => true , pathOf: ( page , view ) => view };
// One for all that an account can open.
Page.openAccount = async ( account ) => {
	const page = await Transport.send( "api_keys.page" , { account } );
	await Picks.take( page.me.id , page.pick );
	return page;
};
Page.openBare = Page.openAccount;
return { Picks , Shared , Sharing , Granting , Links , Trust , ListText , Device , Connection , Transport , Owner , Keys , AppKeys , Docs , Files , Page , Store , Jobs , Undo , OwnerKey , SignIn , Joining , Letting , Carrying , Merge , Union , Linked , Mirrors };` );

// fetchOnce is fetch with a line of its own for each request. Node's own keeps lines open,
// and they are no good after the host was started again.
function fetchOnce( address , { method = "GET" , headers , body , signal } ) {
	return new Promise( ( resolve , reject ) => {
		const sent = request( address , { method , headers , agent: false , signal } , ( answer ) => {
			try {
				resolve( new Response( Readable.toWeb( answer ) , { status: answer.statusCode , headers: Object.entries( answer.headersDistinct ).flatMap( ( [ name , values ] ) => values.map( ( value ) => [ name , value ] ) ) } ) );
			} catch ( error ) {
				reject( error );
			}
		});
		sent.on( "error" , reject );
		sent.end( body );
	});
}

export class Client {
	// open makes one for a host. `place` is where it really is, if that is not its
	// address.
	static async open( address , place = address ) {
		const client = new Client();
		client.Crypt = Crypt;
		client.cookie = "";
		const go = async ( to , options = {} ) => {
			const answer = await fetchOnce( place + to , { ...options , headers: { ...options.headers , Host: new URL( address ).host , Origin: address , Cookie: client.cookie } } );
			client.cookie = answer.headers.get( "Set-Cookie" )?.split( ";" )[ 0 ] ?? client.cookie;
			return answer;
		};
		Object.assign( client , load( { get: ( name ) => name } , { userAgent: "Node" , maxTouchPoints: 0 , locks: { request: async ( name , options , work = options ) => work( {} ) } } , go , { origin: address } ) );
		client.Store.tell = () => {};
		// Whoever uses it says when it goes on.
		client.Mirrors.watch = async () => {};
		// No other tab signs in at the same moment.
		client.Device.dropOld = () => {};
		// There is no IndexedDB here.
		const saved = new Map();
		client.Device.change = async ( work ) => work( {
			put: ( value , name ) => saved.set( name , value ),
			get: ( name ) => ( { result: saved.get( name ) } ),
			delete: ( name ) => saved.delete( name ),
			clear: () => saved.clear(),
		});
		return client;
	}

	// setUp finishes the setup of a host as its owner, who gets a recovery key too.
	async setUp( name , instance ) {
		this.recovery = Crypt.random( 32 );
		const owner = await this.Owner.prepare( this.recovery );
		return this.send( "setup.finish" , { name , instance , owner } );
	}

	// page gives a page of an app with its key, for the account that it names if there are several.
	async page( path , account ) {
		const page = await this.send( "session.open_page" , { path , ...account && { account } } );
		await this.Picks.take( page.me.id , page.pick );
		return page;
	}

	// pick signs and saves what the owner picks: `host` for everything, and `instances` and `people`
	// for some only.
	async pick( picked ) {
		const { Owner , Picks } = this;
		await Owner.catchUp();
		const { key_number: number , sign } = Owner.version.list;
		const { pick } = await this.send( "security.read" );
		const last = pick && ( await Picks.follow( pick.versions , { number , sign } ) ).at( -1 );
		await this.send( "security.save" , await Picks.write( { instances: [] , people: [] , ...picked } , last , number , Owner.secret ) );
	}

	// give seals for the host what it may open of this person's docs, as a browser does with an app
	// that is open.
	async give( page ) {
		return this.Picks.give( page , await this.Sharing.open( page ) );
	}

	// addAccount makes another account of the owner's in an instance, and gives its ID.
	async addAccount( instance , name , role = "owner" ) {
		await this.Owner.catchUp();
		const { version , secret } = this.Owner;
		const id = this.Transport.newId();
		await this.send( "accounts.make" , { name , instance , role , ...await this.Owner.account( id , version.list.key_number , secret ) } );
		await this.Owner.catchUp();
		return id;
	}

	// allow says for each collection that a page writes in that the host can read it.
	async allow( path ) {
		const page = await this.page( path );
		const { newest , all } = await this.Keys.of( page.me.id );
		for ( const { name , id , access , mode , new_docs } of page.collections ) {
			if ( access !== "write" || mode || new_docs !== "host-readable" ) continue;
			const signature = await Crypt.sign( all.get( newest ).signer , "collection.mode" , [ page.instance.id , id , 1 , 1 ] );
			const proof = this.Docs.copy( page , { id } ).proofOf( all.get( newest ) , signature );
			const input = { collection: name , mode: "host-readable" , number: 1 , key_number: newest , signature: Crypt.base64( signature ) , proof };
			const { error } = await this.ask( { verb: "collections.sign_mode" , input , key: page.key } );
			if ( error ) throw new Error( error.message );
		}
	}

	// link makes one for another browser that opens docs too.
	async link() {
		const make = async () => {
			// Another browser may have made a new secret since then.
			await this.Owner.catchUp();
			const { key , input } = this.Owner.forLink();
			return `${( await this.send( "session.new_link" , input ) ).link}&key=${key}`;
		};
		// Many quick tests of one host are the same person, who can send 600 requests in a minute.
		for ( let left = 60; ; left-- ) {
			try { return await make(); } catch ( error ) {
				if ( error.code !== "too_many_requests" || left === 0 ) throw error;
				await new Promise( ( resolve ) => { setTimeout( resolve , 1000 ); } );
			}
		}
	}

	// answer gives what a page gets for a request.
	answer( page , request ) {
		if ( request.verb.startsWith( "docs." ) || request.input?.docs ) return this.Docs.answer( page , request );
		if ( request.verb.startsWith( "files." ) ) {
			this.Page.current = page;
			return this.Files.answer( page , request , () => {} , new AbortController().signal );
		}
		if ( request.verb === "lambdas.result" ) return this.Jobs.result( page , request );
		return this.ask( { ...request , key: page.key } );
	}

	// follow gives all events of a job, until its end.
	async follow( page , id ) {
		const events = [];
		const { error } = await this.Jobs.follow( page , { id } , ( event ) => events.push( event ) , new AbortController().signal );
		if ( error ) throw new Error( `${error.code}: ${error.message}` );
		return events;
	}

	// doc uses a verb of docs or files of a page as the page would.
	async doc( page , verb , input ) {
		const { result , error } = await this.answer( page , { verb , input } );
		if ( error ) throw new Error( `${error.code}: ${error.message}` );
		return result;
	}

	// raw asks the host itself, and gives what it says before anything is opened here.
	async raw( page , verb , input ) {
		const { result , error } = await this.Page.send( page , { verb , input } );
		if ( error ) throw new Error( `${verb}: ${error.code}: ${error.message}` );
		return result;
	}

	async signIn( address ) {
		const { Transport , Device , Connection } = this;
		const parts = new URLSearchParams( address.trim().split( "#" )[ 1 ] );
		Transport.expect( parts.get( "host" ) );
		await Transport.send( "links.use" , { link: parts.get( "link" ) , device: await Device.make() } );
		await Device.keep( Transport.hostKey() );
		// A browser loads the shell again here.
		Connection.end( Connection.current );
		Transport.csrf = ( await Transport.send( "session.me" ) ).csrf;
	}

	// recover opens docs with a recovery key, after a link has signed this one in.
	async recover( secret ) {
		const { Transport , Device , Owner } = this;
		const [ holder , device ] = [ await Owner.holder( "recovery" , "" , secret ) , await Device.make() ];
		const fields = [ await Transport.handshake() , Crypt.fromBase64( device.box ) , Crypt.fromBase64( device.sign ) ];
		const signature = Crypt.base64( await Crypt.sign( holder.key , "holder.sign-in" , fields ) );
		await Transport.send( "holders.sign_in" , { holder: holder.id , signature , device } );
		await Device.keep( Transport.hostKey() );
		await Owner.enterWithHolder( holder , true );
	}

	// step undoes the newest thing that was done on a page, or does it again.
	async step( page , direction ) {
		this.Page.current = page;
		return this.Undo.take( page , await this.Undo.next( page , direction ) , direction , false );
	}

	send( verb , input ) {
		return this.Transport.send( verb , input );
	}

	ask( request ) {
		return this.Transport.ask( request );
	}
}
