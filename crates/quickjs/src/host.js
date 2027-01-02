// What a lambda in JavaScript has besides the language. `native` is from main.rs, and the two
// functions at the end are for it.
( native ) => {
	"use strict";

	/** What each request that is open does with its next part, or with null at its end. */
	const open = new Map();

	/** An error of the host or of a site. If nobody catches it, whoever called the lambda gets it. */
	class HostError extends Error {
		constructor( { message , ...rest } , status ) {
			super( message );
			this.name = "HostError";
			Object.assign( this , rest , { status } );
		}
	}

	/** Sends a request and gives a function for each next part of its answer. */
	const send = ( verb , input , beside ) => {
		const id = native.start( JSON.stringify( { verb , input } ) , beside );
		const parts = [];
		let waiting = null;
		let isOver = false;
		open.set( id , ( part ) => {
			isOver ||= part === null;
			if ( waiting ) {
				const give = waiting;
				waiting = null;
				give( part );
			} else {
				parts.push( part );
			}
			// What nobody reads stays where it is, so that a large file never fills the memory.
			if ( isOver ) open.delete( id );
			else native.pause( id , !waiting );
		});
		return {
			next: () => {
				if ( parts.length ) return Promise.resolve( parts.shift() );
				if ( isOver ) return Promise.resolve( null );
				native.pause( id , false );
				return new Promise( ( give ) => { waiting = give; } );
			},
			stop: () => {
				if ( isOver ) return;
				isOver = true;
				open.delete( id );
				native.stop( id );
			},
		};
	};

	const readEnvelope = ( part ) => {
		if ( !part ) throw new HostError( { code: "host_unreachable" , message: "The host did not answer." } , 500 );
		const { status , result , error } = JSON.parse( native.decode( part ) );
		if ( error ) throw new HostError( error , status );
		return result;
	};

	const toBytes = ( value ) => {
		if ( value === undefined || value === null ) return undefined;
		if ( typeof value === "string" ) return native.encode( value );
		if ( value instanceof ArrayBuffer ) return new Uint8Array( value );
		if ( ArrayBuffer.isView( value ) ) return new Uint8Array( value.buffer , value.byteOffset , value.byteLength );
		throw new TypeError( "these are no bytes and no text" );
	};

	const join = ( parts ) => {
		const all = new Uint8Array( parts.reduce( ( sum , part ) => sum + part.length , 0 ) );
		let at = 0;
		for ( const part of parts ) {
			all.set( part , at );
			at += part.length;
		}
		return all;
	};

	/** The rest of an answer, part by part. One that breaks off says so in a last part. */
	async function* rest( request , end ) {
		try {
			for ( let part ; ( part = await request.next() ) ; ) yield part;
			if ( end ) end();
		} finally {
			request.stop();
		}
	}

	class Answer {
		#request;
		#length;
		constructor( { status , url , headers } , request ) {
			this.status = status;
			this.ok = status >= 200 && status < 300;
			this.url = url;
			this.headers = {
				get: ( name ) => headers[ String( name ).toLowerCase() ] ?? null,
				has: ( name ) => String( name ).toLowerCase() in headers,
				entries: () => Object.entries( headers )[ Symbol.iterator ](),
				[ Symbol.iterator ]: () => Object.entries( headers )[ Symbol.iterator ](),
			};
			this.#request = request;
			this.#length = headers[ "content-length" ];
		}
		get body() {
			return rest( this.#request );
		}
		async bytes() {
			const parts = [];
			for await ( const part of this.body ) parts.push( part );
			const all = join( parts );
			if ( this.#length !== undefined && all.length < Number( this.#length ) ) {
				throw new HostError( { code: "site_failed" , message: "The answer of the site was cut short." } , 502 );
			}
			return all;
		}
		async arrayBuffer() {
			return ( await this.bytes() ).buffer;
		}
		async text() {
			return native.decode( await this.bytes() );
		}
		async json() {
			return JSON.parse( await this.text() );
		}
	}

	// These give events for as long as somebody reads them, and only a lambda that stays gets them.
	const GO_ON = new Set( [ "docs.watch" , "channels.listen" ] );

	/** The events of an answer that goes on. One begins with `data: ` and ends with its line. */
	async function* events( request ) {
		let left = [];
		for ( let part ; ( part = await request.next() ) ; ) {
			for ( let end ; ( end = part.indexOf( 10 ) ) >= 0 ; part = part.subarray( end + 1 ) ) {
				const line = native.decode( join( [ ...left , part.subarray( 0 , end ) ] ) );
				left = [];
				if ( !line.startsWith( "data: " ) ) continue;
				const event = JSON.parse( line.slice( 6 ) );
				if ( event.kind !== "still" ) yield event;
			}
			if ( part.length ) left.push( part );
		}
		readEnvelope( null );
	}

	const host = {
		/** Uses a verb and gives its result. `beside` are the bytes for `files.write`. */
		async call( verb , input = {} , beside = undefined ) {
			if ( verb === "files.read" ) {
				const parts = [];
				for await ( const part of host.stream( verb , input ) ) parts.push( part );
				return join( parts );
			}
			const request = send( verb , input , toBytes( beside ) );
			try {
				return readEnvelope( await request.next() );
			} finally {
				request.stop();
			}
		},

		/**
		 * Gives each part of an answer: the bytes of a file for `files.read`, each event for the verbs
		 * that go on, and else the result.
		 */
		async *stream( verb , input = {} ) {
			const request = send( verb , input );
			try {
				const result = readEnvelope( await request.next() );
				if ( GO_ON.has( verb ) ) {
					yield* events( request );
					return;
				}
				if ( verb !== "files.read" ) {
					yield result;
					return;
				}
				let left = result.length;
				for ( let part ; ( part = await request.next() ) ; left -= part.length ) yield part;
				if ( left > 0 ) readEnvelope( null );
			} finally {
				request.stop();
			}
		},

		/** Asks another site, which has to be in allowed_hosts. */
		async fetch( url , { method , headers = {} , body , redirect } = {} ) {
			const named = typeof headers[ Symbol.iterator ] === "function" ? Object.fromEntries( headers ) : headers;
			const request = send( "fetch" , { url: String( url ) , method , headers: named , redirect } , toBytes( body ) );
			try {
				return new Answer( readEnvelope( await request.next() ) , request );
			} catch ( error ) {
				request.stop();
				throw error;
			}
		},

		Error: HostError,
	};

	const show = ( value ) => {
		if ( typeof value === "string" ) return value;
		if ( value instanceof Error ) return `${value}\n${value.stack ?? ""}`.trim();
		try {
			return JSON.stringify( value ) ?? String( value );
		} catch {
			return String( value );
		}
	};
	const log = ( ...values ) => native.log( values.map( show ).join( " " ) );

	const sleeping = new Map();
	let lastSleep = 0;

	class TextEncoder {
		encoding = "utf-8";
		encode( text = "" ) {
			return native.encode( String( text ) );
		}
	}
	class TextDecoder {
		encoding = "utf-8";
		decode( bytes = new Uint8Array() ) {
			return native.decode( toBytes( bytes ) );
		}
	}

	const SIGNS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	const PLACES = new Map( [ ...SIGNS ].map( ( sign , at ) => [ sign , at ] ) );

	const all = {
		host: Object.freeze( host ),
		console: { log , info: log , debug: log , warn: log , error: log },
		TextEncoder,
		TextDecoder,
		btoa( text ) {
			let out = "";
			for ( let at = 0 ; at < text.length ; at += 3 ) {
				const three = [ 0 , 1 , 2 ].map( ( more ) => text.charCodeAt( at + more ) );
				if ( three.some( ( code ) => code > 255 ) ) throw new RangeError( "btoa takes only signs up to 255" );
				const [ a , b , c ] = three;
				const bits = ( a << 16 ) | ( ( b || 0 ) << 8 ) | ( c || 0 );
				out += SIGNS[ bits >> 18 ] + SIGNS[ ( bits >> 12 ) & 63 ];
				out += Number.isNaN( b ) ? "=" : SIGNS[ ( bits >> 6 ) & 63 ];
				out += Number.isNaN( c ) ? "=" : SIGNS[ bits & 63 ];
			}
			return out;
		},
		atob( text ) {
			const signs = String( text ).replace( /\s+/g , "" ).replace( /={1,2}$/ , "" );
			let [ out , bits , count ] = [ "" , 0 , 0 ];
			for ( const sign of signs ) {
				const place = PLACES.get( sign );
				if ( place === undefined ) throw new RangeError( "this is not Base64" );
				bits = ( ( bits << 6 ) | place ) & 0xffffff;
				count += 6;
				if ( count >= 8 ) {
					count -= 8;
					out += String.fromCharCode( ( bits >> count ) & 255 );
				}
			}
			return out;
		},
		setTimeout( then , wait = 0 , ...values ) {
			const name = lastSleep += 1;
			const request = send( "sleep" , { ms: Math.max( 0 , Math.ceil( Number( wait ) || 0 ) ) } );
			sleeping.set( name , request );
			request.next().then( () => {
				request.stop();
				if ( sleeping.delete( name ) ) then( ...values );
			}).catch( log );
			return name;
		},
		clearTimeout( name ) {
			sleeping.get( name )?.stop();
			sleeping.delete( name );
		},
		crypto: {
			getRandomValues( array ) {
				toBytes( array ).set( native.random( array.byteLength ) );
				return array;
			},
			randomUUID() {
				const bytes = native.random( 16 );
				bytes[ 6 ] = ( bytes[ 6 ] & 15 ) | 64;
				bytes[ 8 ] = ( bytes[ 8 ] & 63 ) | 128;
				const text = [ ...bytes ].map( ( byte ) => byte.toString( 16 ).padStart( 2 , "0" ) ).join( "" );
				return text.replace( /^(.{8})(.{4})(.{4})(.{4})/ , "$1-$2-$3-$4-" );
			},
		},
	};
	for ( const [ name , value ] of Object.entries( all ) ) {
		Object.defineProperty( globalThis , name , { value , writable: true , configurable: true } );
	}

	/** The one function that main.js exports. */
	const mainOf = ( all ) => {
		if ( typeof all.default === "function" ) return all.default;
		const functions = Object.values( all ).filter( ( one ) => typeof one === "function" );
		if ( functions.length === 1 ) return functions[ 0 ];
		throw new TypeError( "main.js has to export one function, such as: export default async ( input ) => ( {} );" );
	};

	const run = async ( line ) => {
		const { input , note , context } = JSON.parse( line );
		const main = mainOf( await import( "main.js" ) );
		if ( note !== undefined ) {
			// One that stays has nobody to answer. Each error ends it, and the host starts it again.
			await main( note , context );
			return null;
		}
		try {
			return { result: ( await main( input , context ) ) ?? null };
		} catch ( error ) {
			// One that has a code is for whoever called. Everything else is a mistake in the lambda.
			if ( typeof error?.code !== "string" ) throw error;
			const { message , stack , name , status , ...rest } = error;
			return { error: { ...rest , message: error.message , status: status ?? 400 } };
		}
	};

	return {
		call( line ) {
			run( line ).then(
				( answer ) => native.finish( true , answer ? JSON.stringify( answer ) : "" ),
				( error ) => native.finish( false , show( error ) ),
			).finally( () => {
				// What was started and not waited for ends with the call.
				for ( const id of open.keys() ) native.stop( id );
				open.clear();
				sleeping.clear();
			});
		},
		deliver( id , part ) {
			open.get( id )?.( part ?? null );
		},
	};
}
