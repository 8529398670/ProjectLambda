// What the shell and its pages ask the host goes through here, and from here through
// the sealed connection.

class HostError extends Error {
	constructor( status , error ) {
		super( error.message );
		this.status = status;
		this.code = error.code;
		this.source = error.source;
		this.details = error.details ?? {};
		this.retryAfter = error.retry_after ?? 0;
	}
}

const Transport = {
	// The CSRF token of this session, from session.me.
	csrf: "",

	// send uses a verb and gives its result, or throws a HostError.
	async send( verb , input = {} ) {
		return ( await this.exchange( verb , input ) ).result;
	},

	// exchange does the same with bytes beside the request, and gives the whole envelope.
	async exchange( verb , input , beside ) {
		const ask = () => this.ask( { verb , input , ...this.csrf && { csrf: this.csrf } } , beside );
		let envelope = await ask();
		if ( envelope.error?.code === "bad_csrf" ) {
			// Nothing was done. A window that began with a page has no token yet, and another tab
			// can have begun a new session.
			this.csrf = ( await this.me() ).csrf;
			envelope = await ask();
		}
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		return envelope;
	},

	// ask sends a request and always gives an envelope. When the host did not
	// answer, it is one made here. `beside` has bytes for the host to go along with it.
	async ask( request , beside ) {
		Live.did( request );
		request = { ...request , request_id: this.newId() };
		let body;
		try {
			body = JSON.stringify( request );
		} catch {
			return this.failed( 400 , "bad_request" , "This cannot be written as JSON." );
		}
		const envelope = await Connection.send( request , body , beside );
		Away.heard( envelope );
		Reports.heard( envelope );
		return envelope;
	},

	// follow sends a request whose answer goes on, as the connection's stream does.
	follow( request , tell , signal ) {
		return Connection.stream( request , tell , signal );
	},

	// expect says which host a link is for, by the fingerprint in it.
	expect( fingerprint ) {
		Connection.expect( fingerprint );
	},

	// expected gives what the last link said, or nothing.
	expected() {
		return Connection.wanted;
	},

	// signNothing lets no connection say which device this is.
	signNothing() {
		Connection.signs = false;
	},

	isOpen() {
		return Connection.current !== null;
	},

	// hostKey is the key of the host that has just answered.
	hostKey() {
		return Connection.current.host;
	},

	// isProved says whether that is known to be the right host.
	isProved() {
		return Connection.current.trusted;
	},

	// main gives the host's own address if this is the one of an app, and nothing if it
	// is the host's own.
	async main() {
		try {
			return ( await Connection.ready( null ) ).main;
		} catch ( error ) {
			throw error instanceof NotConnected ? new HostError( error.envelope.status , error.envelope.error ) : error;
		}
	},

	// handshake gives the hash of the connection in use, which a signature can be tied to.
	async handshake() {
		return ( await Connection.ready( null ) ).hash;
	},

	// restart goes on as the session that has just begun.
	async restart() {
		this.forget();
		this.csrf = ( await this.me() ).csrf;
	},

	// me asks who is signed in. If that is somebody else than before, this tab begins anew.
	async me() {
		const me = await this.send( "session.me" );
		await Device.hear( me.person );
		return me;
	},

	// forget leaves the connection and the session that it was for.
	forget() {
		if ( Connection.current ) Connection.end( Connection.current );
		this.csrf = "";
	},

	// Anything else did not come from the host, such as a page from Cloudflare.
	isEnvelope( value ) {
		if ( typeof value !== "object" || value === null || Array.isArray( value ) ) return false;
		const parts = [ "result" , "job" , "error" ].filter( ( name ) => name in value );
		return typeof value.status === "number" && typeof value.request_id === "string" && parts.length === 1;
	},

	// failed makes the envelope of an error that the shell answers with itself.
	failed( status , code , message , more = {} ) {
		return { status , request_id: this.newId() , error: { code , message , source: "host" , ...more } };
	},

	// crypto.randomUUID is missing on a plain HTTP address.
	newId() {
		const bytes = crypto.getRandomValues( new Uint8Array( 16 ) );
		bytes[ 6 ] = bytes[ 6 ] & 0x0f | 0x40;
		bytes[ 8 ] = bytes[ 8 ] & 0x3f | 0x80;
		const hex = Array.from( bytes , ( byte ) => byte.toString( 16 ).padStart( 2 , "0" ) ).join( "" );
		return hex.replace( /^(.{8})(.{4})(.{4})(.{4})/ , "$1-$2-$3-$4-" );
	},
};
