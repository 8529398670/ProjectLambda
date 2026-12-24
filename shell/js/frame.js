// The locked frame that an app's page runs in, and the channel to it. Nothing
// here knows what a message means.
const Frame = {
	element: null,
	port: null,
	// What the page is told at its start, and who answers its requests.
	greet: null,
	answer: null,
	// What ends each request that is not answered yet, by its number.
	requests: new Map(),

	start() {
		addEventListener( "message" , ( event ) => this.hear( event ) );
	},

	// open is the only place that makes a frame. These three permissions are all
	// a page ever gets, and the host sends the same three as a header.
	open( address , title , { greet , answer } ) {
		this.close();
		const frame = document.createElement( "iframe" );
		frame.setAttribute( "sandbox" , "allow-scripts allow-forms allow-modals" );
		frame.setAttribute( "allow" , "" );
		frame.setAttribute( "referrerpolicy" , "no-referrer" );
		frame.title = title;
		frame.src = address;
		Object.assign( this , { element: frame , greet , answer } );
		document.getElementById( "frame-place" ).append( frame );
		document.body.classList.add( "has-page" );
	},

	close() {
		this.stopAll();
		this.port?.close();
		this.element?.remove();
		Object.assign( this , { element: null , port: null , greet: null , answer: null } );
		document.body.classList.remove( "has-page" );
	},

	// stopAll is for when nobody waits for an answer any more.
	stopAll() {
		for ( const stop of this.requests.values() ) stop.abort();
		this.requests = new Map();
	},

	// hear takes only the page's word that it is ready. A page that loads again
	// says so again, and gets a new channel in place of the old one.
	hear( event ) {
		if ( !this.element || event.source !== this.element.contentWindow || event.origin !== "null" ) return;
		if ( event.data?.host !== "ready" ) return;
		this.stopAll();
		this.port?.close();
		const { port1: port , port2: theirs } = new MessageChannel();
		const { answer , requests } = this;
		port.onmessage = async ( { data } ) => {
			if ( typeof data !== "object" || data === null ) return;
			// The page does not need the answer to this one any more.
			requests.get( data.stop )?.abort();
			if ( typeof data.id !== "number" ) return;
			const { id } = data;
			const stop = new AbortController();
			requests.set( id , stop );
			const envelope = await answer( data , ( progress ) => port.postMessage( { id , progress } ) , stop.signal );
			if ( requests.get( id ) === stop ) requests.delete( id );
			port.postMessage( { ...envelope , id } );
		};
		this.port = port;
		// A locked page has no address that could be named here, so whatever is in
		// the frame gets this. It has nothing secret in it.
		event.source.postMessage( { ...this.greet() , host: "start" } , "*" , [ theirs ] );
		// Keys go to the page from the start, unless someone is using the bar.
		if ( document.activeElement === document.body ) this.element.focus();
	},

	tell( message ) {
		this.port?.postMessage( message );
	},
};
