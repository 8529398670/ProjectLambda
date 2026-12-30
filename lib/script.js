// The library for scripts, in Node and in browsers. It is one file that needs nothing else:
//
//   import { connect } from "./script.js";
//   const host = await connect( { address , fingerprint , key } );
//   const cards = await host.docs.list( "todo/cards" );
//
// The three come from the screen that shows a new API key. Everything is sealed for the host with
// that fingerprint before it leaves, the key too, so nobody on the way can read or change it.
const { sodium , Crypt } = ( () => {
	const kit = {};
	// Where the parts below look for each other. In Node, sodium asks for a few of its modules.
	const require = ( name ) => globalThis.process.getBuiltinModule( name );
	const __dirname = "";
	( function() {
/* sodium.js */
	}).call( kit );
	const { sodium } = kit;
/* known_answers.js */
/* crypto.js */
	return { sodium , Crypt };
})();

export class HostError extends Error {
	constructor( { status , error } ) {
		super( error.message );
		this.name = "HostError";
		this.status = status;
		this.code = error.code;
		this.source = error.source ?? "host";
		this.details = error.details ?? {};
		this.retryAfter = error.retry_after ?? 0;
	}
}

// How long something that could work a moment later is tried again, in milliseconds. A repeat of a
// call that still runs can take as long as the longest call, and an update of the host takes a while.
const TRY_FOR = 30_000;
const RUNS_FOR = 110_000;
const UPDATES_FOR = 180_000;

// How long nothing can come over a stream before it is broken. The host sends something every 20
// seconds.
const QUIET = 45_000;

const BYTES = "application/octet-stream";
const PASSING = new Set( [ "unreachable" , "offline" , "still_running" , "too_many_requests" , "no_room" , "updating" , "stopping" ] );
// These say by themselves which part they are, so a repeat needs no name.
const REPEATS = new Set( [ "files.send" , "files.finish" , "files.cancel" , "lambdas.follow" ] );

const failed = ( code , message , status = 0 ) => new HostError( { status , error: { code , message , source: "script" } } );
const wait = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );
const parse = ( bytes ) => JSON.parse( new TextDecoder().decode( bytes ) );

// pack puts bytes after a message, with the length of the message in front.
function pack( message , beside ) {
	const length = new Uint8Array( 4 );
	new DataView( length.buffer ).setUint32( 0 , message.length );
	return Crypt.join( length , message , beside );
}

function unpack( bytes ) {
	const end = 4 + new DataView( bytes.buffer , bytes.byteOffset ).getUint32( 0 );
	return [ bytes.subarray( 4 , end ) , bytes.subarray( end ) ];
}

// A sealed connection to one host, which is opened anew whenever it ends.
class Line {
	#key;
	#current = null;
	#opening = null;

	constructor( { address , fingerprint , key , fetch: go = globalThis.fetch } ) {
		if ( ![ address , fingerprint , key ].every( ( one ) => typeof one === "string" && one !== "" ) ) throw new TypeError( "connect needs address, fingerprint and key." );
		this.address = new URL( address ).origin;
		this.fingerprint = fingerprint;
		this.#key = key;
		this.fetch = ( ...given ) => go( ...given );
	}

	async load( path , body , signal ) {
		let answer;
		try {
			// A browser would add a cookie by itself, and nothing may come beside a key.
			answer = await this.fetch( this.address + path , { ...body && { method: "POST" , headers: { "Content-Type": BYTES } , body } , credentials: "omit" , cache: "no-store" , redirect: "error" , signal } );
		} catch ( error ) {
			if ( signal?.aborted ) throw error;
			throw failed( "offline" , "The host cannot be reached." );
		}
		return answer;
	}

	async post( path , body ) {
		const answer = await this.load( path , body );
		try {
			return { status: answer.status , bytes: new Uint8Array( await answer.arrayBuffer() ) };
		} catch {
			throw this.unreachable( answer.status );
		}
	}

	unreachable( status = 0 ) {
		return failed( "unreachable" , "The answer did not come from the host." , status );
	}

	// connect agrees on the keys. Only the right host can work out the same ones, so the first
	// answer that opens proves who it is.
	async connect() {
		const { status , bytes: host } = await this.post( "/_host/key" );
		if ( status !== 200 || host.length !== 1216 ) throw this.unreachable( status );
		if ( Crypt.fingerprint( host ) !== this.fingerprint ) throw failed( "other_host" , "This is not the host with that fingerprint." );
		const pair = Crypt.boxPair( Crypt.random( 32 ) );
		const first = Crypt.share( host );
		const sent = Crypt.join( Uint8Array.of( 1 ) , pair.publicKey , first.carrier );
		const answer = await this.post( "/_host/connect" , sent );
		if ( answer.status !== 200 || answer.bytes.length !== 16 + Crypt.CARRIER ) throw this.unreachable( answer.status );
		const second = Crypt.receive( pair , answer.bytes.slice( 16 ) );
		const keys = Crypt.connectionKeys( host , sent , answer.bytes , first.secret , second );
		Crypt.wipe( pair.privateKey , first.secret , second );
		const line = { id: Crypt.uuidText( answer.bytes.slice( 0 , 16 ) ) , keys , next: 1 , most: Infinity };
		const envelope = await this.exchange( line , { verb: "connection.open" , input: { key: this.#key } } );
		if ( !envelope ) throw this.unreachable();
		if ( envelope.error ) throw new HostError( envelope );
		line.most = envelope.result.call_size;
		return line;
	}

	async ready() {
		this.#opening ??= this.#current ? null : this.connect().then( ( line ) => { this.#current = line; } ).finally( () => { this.#opening = null; } );
		await this.#opening;
		return this.#current;
	}

	// message seals a request for its place in a connection.
	message( line , number , request ) {
		const bytes = Crypt.utf8( JSON.stringify( request ) );
		if ( bytes.length > line.most ) throw failed( "too_big" , "That is larger than the host takes." , 413 );
		return Crypt.join( Crypt.uuid( line.id ) , Crypt.number( number ) , Crypt.seal( line.keys.toHost , "wire.to-host" , [ line.id , number ] , bytes ) );
	}

	// exchange gives the envelope that answers a request, or null if the connection ended.
	async exchange( line , request , beside ) {
		const number = line.next++;
		const place = [ line.id , number ];
		const message = this.message( line , number , request );
		const sealed = beside?.length > 0 ? Crypt.seal( line.keys.toHost , "wire.beside" , place , beside ) : new Uint8Array( 0 );
		const answer = await this.post( beside ? "/_host/sealed-bytes" : "/_host/sealed" , beside ? pack( message , sealed ) : message );
		try {
			const [ said , more ] = beside ? unpack( answer.bytes ) : [ answer.bytes ];
			const envelope = parse( Crypt.open( line.keys.toShell , "wire.to-shell" , place , said ) );
			if ( more?.length > 0 ) envelope.beside = Crypt.open( line.keys.toShell , "wire.beside" , place , more );
			return envelope;
		} catch {}
		this.lookEnded( line , answer.bytes );
		// Whether it was done is not known then. Whoever asks says the same again.
		if ( this.#current !== line ) return null;
		throw this.unreachable( answer.status );
	}

	// Anyone in between can say that it ended, so that only leads to a new one.
	lookEnded( line , bytes ) {
		try {
			if ( parse( bytes ).error.code === "connection_ended" && this.#current === line ) this.#current = null;
		} catch {}
	}

	async ask( request , beside ) {
		const line = await this.ready();
		const envelope = await this.exchange( line , { ...request , key: this.#key } , beside );
		if ( !envelope ) throw this.unreachable();
		if ( envelope.error ) throw new HostError( envelope );
		return envelope;
	}

	// stream gives what comes after the answer. It throws if it broke before the end.
	async *stream( request , signal ) {
		const quiet = new AbortController();
		const stop = () => quiet.abort();
		signal?.addEventListener( "abort" , stop );
		let timer;
		const hear = () => { clearTimeout( timer ); timer = setTimeout( stop , QUIET ); };
		try {
			const line = await this.ready();
			const number = line.next++;
			hear();
			const answer = await this.load( "/_host/sealed-stream" , this.message( line , number , { ...request , key: this.#key } ) , quiet.signal );
			if ( !answer.headers.get( "Content-Type" )?.startsWith( "text/event-stream" ) ) {
				this.lookEnded( line , new Uint8Array( await answer.arrayBuffer() ) );
				throw this.unreachable( answer.status );
			}
			let [ text , next ] = [ "" , 0 ];
			for await ( const part of answer.body.pipeThrough( new TextDecoderStream() ) ) {
				hear();
				const parts = ( text + part ).split( "\n\n" );
				text = parts.pop();
				for ( const one of parts ) {
					// The others only say that the line is open.
					if ( !one.startsWith( "data: " ) ) continue;
					const sealed = Uint8Array.from( atob( one.slice( 6 ) ) , ( sign ) => sign.charCodeAt( 0 ) );
					// Each only opens in its own place, so none can be left out or come twice.
					const event = parse( next === 0 ? Crypt.open( line.keys.toShell , "wire.to-shell" , [ line.id , number ] , sealed ) : Crypt.open( line.keys.toShell , "wire.event" , [ line.id , number , next ] , sealed ) );
					if ( next++ === 0 ) {
						if ( event.error ) throw new HostError( event );
					} else if ( event.kind === "end" ) {
						return;
					} else {
						yield event;
					}
				}
			}
			throw this.unreachable();
		} catch ( error ) {
			throw error instanceof HostError || signal?.aborted ? error : this.unreachable();
		} finally {
			clearTimeout( timer );
			signal?.removeEventListener( "abort" , stop );
			quiet.abort();
		}
	}
}

// again does something that can fail in passing until it works, and says how often it was tried.
async function again( work , signal ) {
	const start = Date.now();
	for ( let tried = 0; ; tried++ ) {
		try {
			return await work();
		} catch ( error ) {
			if ( !( error instanceof HostError ) || !PASSING.has( error.code ) || signal?.aborted ) throw error;
			const long = { still_running: RUNS_FOR , updating: UPDATES_FOR , stopping: UPDATES_FOR }[ error.code ] ?? TRY_FOR;
			const time = Math.max( error.retryAfter * 1000 , Math.min( 500 * 2 ** tried , 8000 ) * ( 0.75 + Math.random() / 2 ) );
			if ( Date.now() + time > start + long ) throw error;
			await wait( time );
		}
	}
}

// plain asks the host before there is a key. It goes over HTTPS as it is, and nothing in it is secret.
async function plain( address , verb , input ) {
	let answer;
	try {
		answer = await fetch( `${address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" } , body: JSON.stringify( { verb , input } ) , credentials: "omit" , cache: "no-store" , redirect: "error" } );
		answer = await answer.json();
	} catch {
		throw failed( "offline" , "The host cannot be reached." );
	}
	if ( answer.error ) throw new HostError( answer );
	return answer.result;
}

// ask is for an app that runs elsewhere, such as an extension, and has no key yet. The app on the
// host has to list it under clients. It gives a link that the person opens in a browser, and a code
// that they see there too. key waits for their yes and gives what connect takes, to be kept where
// no web page can read it.
export async function ask( { address: given , app , client , instance } ) {
	if ( Crypt.trouble === "broken" ) await Crypt.start();
	if ( Crypt.trouble ) throw failed( Crypt.trouble , "Nothing can be sealed here. Node 22 or a browser of today can." );
	const address = new URL( given ).origin;
	const pair = Crypt.boxPair( Crypt.random( 32 ) );
	const id = Crypt.fingerprint( pair.publicKey );
	// Only the link has it, after the #, and no browser sends that part. Anybody can seal something for the
	// public half, so without it somebody on the way could answer with a host of their own.
	const proof = Crypt.base64( Crypt.random( 16 ) );
	await again( () => plain( address , "clients.ask" , { app , client , public: Crypt.base64( pair.publicKey ) , ...instance && { instance } } ) );
	return {
		link: `${address}/_host/allow#${id}.${proof}`,
		code: Crypt.code( id ),
		async key( { signal } = {} ) {
			for ( ; ; ) {
				const { state , sealed } = await again( () => plain( address , "clients.take" , { id } ) , signal );
				if ( state === "refused" ) throw failed( "refused" , "The person said no." );
				if ( state === "allowed" ) {
					const { proof: given , ...inside } = parse( Crypt.openBox( pair , "client.key" , [ id ] , Crypt.fromBase64( sealed ) ) );
					if ( given !== proof ) throw failed( "wrong_answer" , "Somebody on the way answered, and not the person." );
					return inside;
				}
				await wait( 1500 );
				signal?.throwIfAborted();
			}
		},
	};
}

// verbs gives what a script uses. `account` is for a key that has several.
function verbs( line , account ) {
	const exchange = ( verb , input , beside ) => {
		const request = { verb , input , ...account && { account } , ...!REPEATS.has( verb ) && { idempotency_key: crypto.randomUUID() } };
		// The host does the same request only once, however often it comes.
		return again( () => line.ask( request , beside ) );
	};
	const send = async ( verb , input = {} ) => ( await exchange( verb , input ) ).result ?? null;

	async function all( verb , input , mark = "cursor" ) {
		const found = [];
		for ( let from; ; ) {
			const part = await send( verb , { ...input , ...from && { [ mark ]: from } } );
			found.push( ...part.items );
			from = mark === "after" ? part.after : part.next;
			if ( !from ) return found;
		}
	}

	async function start( lambda , input = {} , { docs , into , about , callback } = {} ) {
		const request = { lambda , input , ...docs && { docs } , ...into && { into } , ...about && { about } , ...callback && { callback } };
		return ( await exchange( "lambdas.start" , request ) ).job;
	}

	async function* follow( id , { after , signal } = {} ) {
		for ( let tried = 0; ; tried++ ) {
			try {
				for await ( const event of line.stream( { verb: "lambdas.follow" , input: { id , ...after && { after } } , ...account && { account } } , signal ) ) {
					tried = 0;
					after = event.at ?? after;
					yield event;
				}
				return;
			} catch ( error ) {
				if ( !( error instanceof HostError ) || !PASSING.has( error.code ) || tried >= 8 || signal?.aborted ) throw error;
				await wait( Math.max( error.retryAfter * 1000 , Math.min( 500 * 2 ** tried , 8000 ) ) );
			}
		}
	}

	async function put( collection , doc , file , { name = file.name , type = file.type || BYTES , copy_of , copy } = {} ) {
		if ( !( file instanceof Blob ) ) throw new TypeError( "A file has to be a Blob or a File." );
		for ( let left = 3; ; left-- ) {
			const input = { collection , doc , name , type , in_pieces: true , ...copy_of && { copy_of , copy } };
			const { id , piece } = ( await exchange( "files.start" , input , new Uint8Array( 0 ) ) ).result;
			try {
				for ( let at = 0; at * piece < file.size; at++ ) {
					const part = new Uint8Array( await file.slice( at * piece , ( at + 1 ) * piece ).arrayBuffer() );
					await exchange( "files.send" , { file: id , piece: at } , part );
				}
				return await send( "files.finish" , { file: id } );
			} catch ( error ) {
				// The host was started again, and knows nothing of it any more.
				if ( error.code === "no_file" && left > 1 ) continue;
				await send( "files.cancel" , { file: id } ).catch( () => {} );
				throw error;
			}
		}
	}

	// read gives the pieces of a file, one after the other.
	async function* read( id , { size } = {} ) {
		for ( let piece = 0 , pieces = 1; piece < pieces; piece++ ) {
			const { result , beside } = await exchange( "files.read" , { file: id , piece , ...size && { copy: size } } , new Uint8Array( 0 ) );
			( { pieces } = result );
			yield { about: result , bytes: beside ?? new Uint8Array( 0 ) };
		}
	}

	return {
		// send uses any verb that a key can use, for those that have no function here.
		send,
		// forAccount gives the same for another account of a key that has several.
		forAccount: ( id ) => verbs( line , id ),
		me: () => send( "people.me" ),
		// describe says what a lambda takes and gives.
		describe: ( lambda ) => send( "lambdas.describe" , { lambda } ),

		// As in the library for pages. An answer about end-to-end docs that this key cannot open
		// says in closed how many there were.
		docs: {
			get: ( collection , id , options ) => send( "docs.get" , { ...options , collection , ...Array.isArray( id ) ? { ids: id } : { id } } ),
			create: ( collection , data , options ) => send( "docs.create" , { ...options , collection , data } ),
			set: ( collection , id , fields , options ) => send( "docs.set" , { ...options , collection , id , fields } ),
			replace: ( collection , id , data , options ) => send( "docs.replace" , { ...options , collection , id , data } ),
			remove: ( collection , id , fields , options ) => send( "docs.remove" , { ...options , collection , id , fields } ),
			delete: ( collection , id , options ) => send( "docs.delete" , { ...options , collection , id } ),
			addToNumber: ( collection , id , field , by , options ) => send( "docs.add_to_number" , { ...options , collection , id , field , by } ),
			addToList: ( collection , id , field , items , options ) => send( "docs.add_to_list" , { ...options , collection , id , field , items } ),
			removeFromList: ( collection , id , field , items , options ) => send( "docs.remove_from_list" , { ...options , collection , id , field , items } ),
			query: ( collection , query ) => send( "docs.query" , { ...query , collection } ),
			list: ( collection , options ) => all( "docs.list" , { limit: 500 , ...options , collection } ),
			trash: ( collection , options ) => all( "docs.trash" , { ...options , collection } ),
			restore: ( collection , id ) => send( "docs.restore" , { collection , id } ),
			copies: ( collection , id , options ) => send( "docs.copies" , { ...options , collection , id } ),
			goBack: ( collection , id , revision ) => send( "docs.go_back" , { collection , id , revision } ),
			batch: async ( changes , options ) => ( await send( "docs.batch" , { ...options , changes } ) ).results,
			async purge( collection , id ) {
				let more = true;
				while ( more ) ( { more } = await send( "docs.purge" , { collection , ...id === undefined ? { all: true } : { id } } ) );
			},
		},

		// A file is a Blob. put gives what is known of the new one, and get that with blob. read is
		// for "for await", and gives a large one piece by piece, each with about and bytes.
		files: {
			put,
			read,
			async get( id , options ) {
				const parts = [];
				let about;
				for await ( const part of read( id , options ) ) {
					about = part.about;
					parts.push( part.bytes );
				}
				const { pieces: _ , ...known } = about;
				return { ...known , blob: new Blob( parts , { type: about.type } ) };
			},
			list: ( collection , doc ) => all( "files.list" , { collection , doc } , "after" ),
			rename: ( id , name ) => send( "files.rename" , { file: id , name } ),
			delete: ( id , { forGood = false } = {} ) => send( "files.delete" , { file: id , for_good: forGood } ),
			trash: async ( collection ) => ( await send( "files.trash" , { collection } ) ).items,
			restore: ( id ) => send( "files.restore" , { file: id } ),
			purge: ( id ) => send( "files.purge" , { file: id } ),
		},

		call: ( lambda , input = {} , { docs , into } = {} ) => send( "lambdas.call" , { lambda , input , ...docs && { docs } , ...into && { into } } ),
		start,
		// follow gives everything that happens in a job, and goes on after a break.
		follow,
		stream: async function* ( lambda , input , options ) { yield* follow( await start( lambda , input , options ) ); },
		job: ( id ) => send( "lambdas.status" , { id } ),
		async result( id ) {
			for await ( const event of follow( id ) ) if ( [ "finished" , "failed" , "cancelled" ].includes( event.state ) ) break;
			return send( "lambdas.result" , { id } );
		},
		cancel: ( id ) => send( "lambdas.cancel" , { id } ),
		jobs: ( options = {} ) => send( "lambdas.jobs" , options ),
		jobLog: async ( id ) => ( await send( "lambdas.log" , { id } ) ).lines,

		// Schedules run a lambda while nobody is there: at a time with cron or at, or with changes when
		// a doc of a collection was changed. There is one of each name, and saving it again changes it.
		// save takes { name , lambda , input , cron or at or changes , zone , collections , label }.
		// collections says what it can read or change, and without it that is what the lambda lists. It
		// opens no end-to-end docs. list has when each runs next, and why one is paused.
		schedules: {
			save: ( schedule ) => send( "schedules.save" , schedule ),
			list: ( options = {} ) => send( "schedules.list" , options ),
			run: async ( id ) => ( await send( "schedules.run" , { id } ) ).job,
			pause: ( id ) => send( "schedules.pause" , { id } ),
			resume: ( id ) => send( "schedules.resume" , { id } ),
			delete: ( id , options = {} ) => send( "schedules.delete" , { ...options , id } ),
		},

		groups: { list: async () => ( await send( "groups.list" ) ).items },
		people: {
			find: async ( text = "" ) => ( await send( "people.find" , { text } ) ).items,
			byId: async ( ids ) => ( await send( "people.find" , { ids } ) ).items,
		},
	};
}

// connect gives what a script uses. options has address, fingerprint and key, and can have account,
// the ID of one, if the key has several.
export async function connect( { account , ...options } ) {
	if ( Crypt.trouble === "broken" ) await Crypt.start();
	if ( Crypt.trouble ) throw failed( Crypt.trouble , "Nothing can be sealed here. Node 22 or a browser of today can." );
	const line = new Line( options );
	await again( () => line.ready() );
	return verbs( line , account );
}
