// The sealed connection to the host. Only transport.js uses it. Whatever carries the
// traffic can see that something was sent, and cannot read it, change it, or answer
// it.
//
// A connection can end at any time, such as when the host starts again. Then a new
// one is opened here, and nobody notices. The host says on it which of the messages
// without an answer it had taken. Those are never sent again.

// Why there is no connection, as the envelope that whoever asked gets.
class NotConnected extends Error {
	constructor( envelope ) {
		super( envelope.error.code );
		this.envelope = envelope;
	}
}

const Connection = {
	// The one in use: its id, its keys, the host it is with, and the numbers of the
	// messages that nobody has an answer to yet.
	current: null,
	// The promise of the next one, while it is being opened.
	opening: null,
	// Those that ended with messages whose fate is not known yet.
	ended: [],
	// The fingerprint in the link that was opened, which counts more than what this
	// browser remembers.
	wanted: "",
	// Whether it says which device this is. For somebody with a link it does not.
	signs: true,

	TRIES: 3,
	// A bigger request does not go beside the opening, because it may have to be sent
	// twice.
	RIDES: 60_000,
	BYTES: "application/octet-stream",
	// How long nothing can come over a stream before it is broken, in milliseconds. The host
	// sends something every 20 seconds.
	QUIET: 45_000,
	// What may be sent before anybody proved which host this is. None says anything
	// that is worth something elsewhere. Every link says which host it is for before it is used,
	// and only what an icon starts with cannot.
	UNPROVED: [ "session.me" , "session.ways" , "links.use" , "holders.sign_in" , "passkeys.sign_in" , "passwords.sign_in" ],

	// Whether that was done already.
	hasLooked: false,

	// expect says which host a link is for.
	expect( fingerprint ) {
		this.wanted = fingerprint;
		if ( this.current && !this.isWanted( this.current ) ) this.end( this.current );
	},

	// isWanted also trusts a connection from before the link, if it is with that host.
	isWanted( connection ) {
		if ( !this.wanted ) return true;
		if ( connection.fingerprint !== this.wanted ) return false;
		connection.trusted = true;
		return true;
	},

	// send gives the envelope that answers a request. The request is never done twice,
	// even if it had to be sent again. `beside` has bytes that go along, which are sealed
	// already. Then the envelope has those that came back.
	async send( { verb , key } , body , beside = null ) {
		const bytes = Crypt.utf8( body );
		let attempt = null;
		try {
			for ( let left = this.TRIES; left > 0; left-- ) {
				const rider = attempt || beside ? null : this.rider( verb , body , bytes );
				const connection = await this.ready( rider );
				if ( rider?.answer ) return rider.answer;
				attempt ??= rider?.attempt;
				if ( attempt && this.wasTaken( attempt ) ) return this.unreachable();

				// Nobody has proved yet that it is the right host, so it is told nothing
				// but that somebody is there, or what signs them in where it knows no list of theirs.
				if ( !connection.trusted && !this.UNPROVED.includes( verb ) ) {
					// A page that was open is closed by the same code as from the host.
					const code = key ? "key_expired" : "not_signed_in";
					return Transport.failed( 401 , code , "Nobody is signed in in this browser." );
				}
				if ( bytes.length > connection.callSize ) {
					return Transport.failed( 413 , "too_big" , "That is larger than the host takes." , { details: { limit: connection.callSize , size: bytes.length } } );
				}
				this.settle( attempt );
				attempt = this.attempt( connection );
				const answer = await this.exchange( attempt , bytes , beside );
				if ( answer ) {
					this.lookWhy( connection , answer );
					return answer;
				}
				this.end( connection );
			}
			return this.unreachable();
		} catch ( error ) {
			if ( error instanceof NotConnected ) return error.envelope;
			throw error;
		} finally {
			this.settle( attempt );
		}
	},

	// lookWhy finds out why nobody is signed in any more. Only a new connection says whether
	// somebody removed this browser.
	lookWhy( connection , { error } ) {
		if ( this.hasLooked || !connection.isSigned || error?.code !== "not_signed_in" || error.source !== "host" ) return;
		this.hasLooked = true;
		this.end( connection );
		this.ready( null ).catch( ( error ) => console.warn( error ) );
	},

	unreachable( status = 0 , more = {} ) {
		return Transport.failed( status , "unreachable" , Text.get( "errors.unreachable" ) , { ...more , source: "browser" } );
	},

	// One message.

	// attempt takes the next number of a connection.
	attempt( connection ) {
		const number = connection.next++;
		connection.pending.add( number );
		return { connection , number , at: Date.now() , ticks: performance.now() };
	},

	// settle is for when nobody needs to know any more what became of a message.
	settle( attempt ) {
		attempt?.connection.pending.delete( attempt.number );
	},

	// exchange sends one message and gives the envelope that answers it, or null if
	// the connection is said to have ended. Anyone in between can say that, so it only
	// leads to a new connection.
	async exchange( { connection , number } , bytes , beside = null ) {
		const { id , keys } = connection;
		const sealed = Crypt.seal( keys.toHost , "wire.to-host" , [ id , number ] , bytes );
		const message = Crypt.join( Crypt.uuid( id ) , Crypt.number( number ) , sealed );
		const answer = await ( beside ? this.post( "/_host/sealed-bytes" , this.pack( message , beside ) ) : this.post( "/_host/sealed" , message ) );
		let envelope = null;
		try {
			const [ sealed , more ] = beside ? this.unpack( answer.bytes ) : [ answer.bytes ];
			envelope = this.parse( Crypt.open( keys.toShell , "wire.to-shell" , [ id , number ] , sealed ) );
			if ( envelope && beside ) envelope.beside = more;
		} catch {}
		if ( envelope ) return envelope;
		if ( this.parse( answer.bytes )?.error?.code === "connection_ended" ) return null;
		return this.unreachable( answer.status );
	},

	// stream sends a request whose answer more can follow, and tells each of these events. It
	// gives an envelope: the host's own if that is an error, one with a result when the stream
	// was complete, and otherwise that the host cannot be reached. Whoever asked can try again,
	// because such a request changes nothing.
	async stream( request , tell , signal ) {
		const quiet = new AbortController();
		const stop = () => quiet.abort();
		let timer;
		const wait = () => { clearTimeout( timer ); timer = setTimeout( stop , this.QUIET ); };
		signal.addEventListener( "abort" , stop );
		let attempt = null;
		try {
			const connection = await this.ready( null );
			if ( !connection.trusted ) return Transport.failed( 401 , "key_expired" , "Nobody is signed in in this browser." );
			attempt = this.attempt( connection );
			const { number } = attempt;
			const { id , keys } = connection;
			const bytes = Crypt.utf8( JSON.stringify( { ...request , request_id: Transport.newId() } ) );
			const message = Crypt.join( Crypt.uuid( id ) , Crypt.number( number ) , Crypt.seal( keys.toHost , "wire.to-host" , [ id , number ] , bytes ) );
			wait();
			const answer = await fetch( "/_host/sealed-stream" , { method: "POST" , headers: { "Content-Type": this.BYTES } , body: message , signal: quiet.signal } );
			if ( !answer.headers.get( "Content-Type" )?.startsWith( "text/event-stream" ) ) {
				// Anyone in between can have written it. The next one that is opened knows more.
				if ( this.parse( new Uint8Array( await answer.arrayBuffer() ) )?.error?.code === "connection_ended" ) this.end( connection );
				return this.unreachable( answer.status );
			}
			// The first one is the answer. Each of the others only opens in its own place, so
			// none can be left out, changed, or come twice.
			let next = 0;
			for await ( const sealed of this.eventsOf( answer.body , wait ) ) {
				if ( next === 0 ) {
					const envelope = this.parse( Crypt.open( keys.toShell , "wire.to-shell" , [ id , number ] , sealed ) );
					if ( !envelope || envelope.error ) return envelope ?? this.unreachable();
				} else {
					const event = JSON.parse( new TextDecoder().decode( Crypt.open( keys.toShell , "wire.event" , [ id , number , next ] , sealed ) ) );
					tell( event );
					if ( event.kind === "end" ) return { status: 200 , request_id: Transport.newId() , result: {} };
				}
				next++;
			}
			return this.unreachable();
		} catch ( error ) {
			// It broke in the middle, or somebody changed it.
			return error instanceof NotConnected ? error.envelope : this.unreachable();
		} finally {
			clearTimeout( timer );
			signal.removeEventListener( "abort" , stop );
			quiet.abort();
			this.settle( attempt );
		}
	},

	// eventsOf gives the bytes of each event of a stream. `hear` is told that something came.
	async *eventsOf( body , hear ) {
		const reader = body.pipeThrough( new TextDecoderStream() ).getReader();
		let text = "";
		for ( ;; ) {
			const { done , value } = await reader.read();
			if ( done ) return;
			hear();
			const parts = ( text + value ).split( "\n\n" );
			text = parts.pop();
			// The others only say that the line is open.
			for ( const part of parts ) if ( part.startsWith( "data: " ) ) yield Uint8Array.from( atob( part.slice( 6 ) ) , ( sign ) => sign.charCodeAt( 0 ) );
		}
	},

	// pack puts bytes after a message, with the length of the message in front.
	pack( message , beside ) {
		const length = new Uint8Array( 4 );
		new DataView( length.buffer ).setUint32( 0 , message.length );
		return Crypt.join( length , message , beside );
	},

	// unpack takes the two apart again.
	unpack( bytes ) {
		const end = 4 + new DataView( bytes.buffer , bytes.byteOffset ).getUint32( 0 );
		return [ bytes.subarray( 4 , end ) , bytes.subarray( end ) ];
	},

	// parse gives the envelope in some bytes, or null.
	parse( bytes ) {
		try {
			const value = JSON.parse( new TextDecoder().decode( bytes ) );
			return Transport.isEnvelope( value ) ? value : null;
		} catch {
			return null;
		}
	},

	async post( path , body ) {
		return this.load( path , { method: "POST" , headers: { "Content-Type": this.BYTES } , body } );
	},

	async load( path , options ) {
		let answer;
		try {
			answer = await fetch( path , options );
		} catch {
			throw new NotConnected( Transport.failed( 0 , "offline" , Text.get( "errors.offline" ) , { source: "browser" } ) );
		}
		Updating.heard( answer.status );
		try {
			return { status: answer.status , bytes: new Uint8Array( await answer.arrayBuffer() ) };
		} catch {
			throw new NotConnected( this.unreachable( answer.status ) );
		}
	},

	// What became of a message without an answer.

	// end stops using a connection. The next one asks about its messages.
	end( connection ) {
		if ( this.current === connection ) this.current = null;
		if ( !connection.verdict && !this.ended.includes( connection ) ) this.ended.push( connection );
	},

	// wasTaken says whether the host may have done what an attempt asked for.
	wasTaken( { connection , number , at , ticks } ) {
		const { verdict } = connection;
		if ( !verdict ) return true;
		if ( verdict.taken ) return verdict.taken.includes( number );
		// The host does not know this connection, so it will never take anything from it
		// now. It had not before either, if the message is newer than all that the host
		// has forgotten. One of the clocks stops while some computers sleep, and the
		// other one can be set.
		const age = Math.max( verdict.at - at , verdict.ticks - ticks );
		return at > verdict.at || age >= verdict.remembers;
	},

	// Opening one.

	// rider gives what a request needs to go beside the opening, if it may.
	rider( verb , body , bytes ) {
		// A lambda can take long, and everything else would wait for it.
		if ( verb === "lambdas.call" || bytes.length > this.RIDES ) return null;
		return { verb , body , answer: null , attempt: null };
	},

	// ready gives the connection in use, or opens one. The rider goes along if this is
	// what opens it.
	async ready( rider ) {
		while ( !this.current ) {
			this.opening ??= this.open( rider ).finally( () => { this.opening = null; } );
			const connection = await this.opening;
			// A link to another host may have been opened since then.
			if ( this.isWanted( connection ) ) return connection;
			this.end( connection );
		}
		return this.current;
	},

	async open( rider ) {
		let known = true;
		let { signs } = this;
		for ( let left = this.TRIES; left > 0; left-- ) {
			const { connection , signature } = await this.connect( known , signs );
			// It goes along only once. After that nobody knows what became of it.
			const rides = rider && !rider.attempt && ( connection.trusted || rider.verb === "session.me" );
			const ended = this.ended.filter( ( { pending } ) => pending.size > 0 );
			const input = { old: ended.map( ( { id , pending } ) => ( { connection: id , numbers: [ ...pending ] } ) ) };
			if ( signature ) input.signature = signature;
			if ( rides ) input.request = rider.body;

			const attempt = this.attempt( connection );
			if ( rides ) rider.attempt = attempt;
			const request = { verb: "connection.open" , request_id: Transport.newId() , input };
			const envelope = await this.exchange( attempt , Crypt.utf8( JSON.stringify( request ) ) );
			if ( !envelope ) {
				// The host may have another key than the one this browser remembers.
				known = false;
				this.end( connection );
				if ( !rides ) this.settle( attempt );
				continue;
			}
			this.settle( attempt );
			if ( envelope.error ) {
				// Nothing was done, so the request may go along with the next one.
				if ( rides ) rider.attempt = null;
				if ( envelope.error.code !== "bad_signature" || !signs ) throw new NotConnected( envelope );
				signs = false;
				continue;
			}
			this.hear( ended , envelope.result );
			// Nobody waits for that. Whatever is asked for finds nobody signed in.
			// Only the host that this browser knows can say it, because everything here goes then.
			if ( envelope.result.removed && signature && connection.trusted ) Removed.begin();
			if ( rides ) rider.answer = this.parse( Crypt.utf8( envelope.result.answer ) ) ?? this.unreachable();
			connection.callSize = envelope.result.call_size;
			connection.isSigned = Boolean( signature );
			connection.main = envelope.result.main ?? "";
			this.current = connection;
			return connection;
		}
		throw new NotConnected( this.unreachable() );
	},

	// hear takes in what the host says about the connections before.
	hear( ended , { old , remembers_ms } ) {
		for ( const connection of ended ) {
			const { taken } = old.find( ( one ) => one.connection === connection.id );
			connection.verdict = { taken , remembers: remembers_ms , at: Date.now() , ticks: performance.now() };
		}
		this.ended = this.ended.filter( ( { verdict , pending } ) => !verdict && pending.size > 0 );
	},

	// connect agrees on the keys. Only the right host can work out the same ones, so
	// the first sealed answer proves who it is.
	async connect( known , signs ) {
		const saved = await Device.read();
		const remembered = saved ? Crypt.fingerprint( saved.host ) : "";
		const wanted = this.wanted || remembered;
		const host = known && saved && remembered === wanted ? saved.host : await this.hostKey( wanted );

		const pair = Crypt.boxPair( Crypt.random( 32 ) );
		const first = Crypt.share( host );
		const sent = Crypt.join( Uint8Array.of( 1 ) , pair.publicKey , first.carrier );
		const answer = await this.post( "/_host/connect" , sent );
		if ( answer.status !== 200 || answer.bytes.length !== 16 + Crypt.CARRIER ) {
			// Anyone in between can have written it, so only how long to wait counts.
			const { retry_after } = this.parse( answer.bytes )?.error ?? {};
			throw new NotConnected( this.unreachable( answer.status , Number.isFinite( retry_after ) ? { retry_after } : {} ) );
		}
		const second = Crypt.receive( pair , answer.bytes.slice( 16 ) );
		const { hash , ...keys } = Crypt.connectionKeys( host , sent , answer.bytes , first.secret , second );
		Crypt.wipe( pair.privateKey , first.secret , second );

		const connection = {
			id: Crypt.uuidText( answer.bytes.slice( 0 , 16 ) ),
			hash,
			keys,
			host,
			fingerprint: Crypt.fingerprint( host ),
			trusted: wanted !== "",
			next: 1,
			pending: new Set(),
			callSize: 0,
			isSigned: false,
			// The host's own address, if this is the one of an app.
			main: "",
			// Which of its messages the host had taken, once a later connection knows.
			verdict: null,
		};
		const isSigned = signs && saved && remembered === wanted;
		const signature = isSigned ? Crypt.base64( await Crypt.sign( saved.signer , "connection.open" , [ hash ] ) ) : null;
		return { connection , signature };
	},

	// hostKey asks for the host's key and stops if it is not the wanted one.
	async hostKey( wanted ) {
		const { status , bytes } = await this.load( "/_host/key" );
		if ( status !== 200 || bytes.length !== 1216 ) throw new NotConnected( this.unreachable( status ) );
		if ( wanted && Crypt.fingerprint( bytes ) !== wanted ) {
			throw new NotConnected( Transport.failed( 0 , "other_host" , Text.get( "errors.other_host" ) , { source: "browser" } ) );
		}
		return bytes;
	},
};
