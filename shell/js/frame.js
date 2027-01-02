// The locked frame that an app's page runs in, and the channel to it. Nothing
// here knows what a message means.
const Frame = {
	element: null,
	// The locked one, which is inside of another if this browser kept the page.
	locked: null,
	// Where the page comes from: an address, or what this browser kept.
	source: "",
	port: null,
	hadFocus: false,
	// What the page is told at its start, and who answers its requests.
	greet: null,
	answer: null,
	// What of the browser the page can use inside itself.
	allow: "",
	// Who hears which shortcut of the host was pressed in the page.
	press: null,

	// How long a page has to say where it is, before it is loaded again, in milliseconds.
	LEAVES: 300,

	// How long a page that has loaded can stay covered, in milliseconds. One without the library
	// never says that it has its colors.
	COVERED: 1000,
	covered: 0,

	// Why a request ends when the page asked for that, and was not just closed.
	ASKED: "asked",

	// The one that is shown until the next one has its colors.
	old: null,
	// Who waits for the page to say where it is.
	leaves: null,
	// Whether the page has something that is not saved, and who waits until it has not. It gets
	// SAVES milliseconds for that when the person goes elsewhere.
	SAVES: 2000,
	hasUnsaved: false,
	saved: null,

	// What ends each request that is not answered yet, by its number.
	requests: new Map(),

	start() {
		addEventListener( "message" , ( event ) => this.hear( event ) );
	},

	// open is the only place that makes a frame. These three permissions are all
	// a page ever gets, and the host sends the same three as a header.
	open( source , title , { greet , answer , press , allow } ) {
		this.close();
		Object.assign( this , { greet , answer , press , allow } );
		this.add( source , title );
		document.body.classList.add( "has-page" );
	},

	add( source , title ) {
		this.source = source;
		const frame = this.make( document , title , typeof source !== "string" );
		if ( typeof source === "string" ) {
			this.locked = frame;
			frame.src = source;
		} else {
			// The empty page around it comes from the service worker, and has the policy that the
			// locked one takes over.
			this.locked = null;
			frame.src = `${SavedPages.WRAPPER}?${new URLSearchParams( { map: source.map , wasm: source.wasm } )}`;
			frame.addEventListener( "load" , () => {
				if ( this.element !== frame ) return;
				const inside = frame.contentDocument;
				this.locked = this.make( inside , title );
				Object.assign( this.locked.style , { position: "fixed" , inset: "0" , width: "100%" , height: "100%" , border: "0" } );
				this.locked.srcdoc = source.html;
				inside.body.append( this.locked );
			} , { once: true } );
		}
		// Until the page has its colors, only the background of the theme is there. The page can
		// have the focus already.
		frame.className = "is-covered";
		frame.addEventListener( "load" , () => { this.covered = setTimeout( () => this.uncover() , this.COVERED ); } , { once: true } );
		this.element = frame;
		document.getElementById( "frame-place" ).append( frame );
	},

	// make gives a frame. The one around a page that this browser kept has nothing in it but that.
	make( document , title , isAround = false ) {
		const frame = document.createElement( "iframe" );
		if ( !isAround ) frame.setAttribute( "sandbox" , "allow-scripts allow-forms allow-modals" );
		frame.setAttribute( "allow" , this.allow );
		frame.setAttribute( "referrerpolicy" , "no-referrer" );
		frame.title = title;
		return frame;
	},

	// again loads the page anew. What there was stays to be seen until the new one is drawn, and
	// `place` takes where the page was, for the start of the next.
	async again( take ) {
		const old = this.element;
		if ( !old || this.old ) return;
		const place = await new Promise( ( resolve ) => {
			this.leaves = resolve;
			setTimeout( resolve , this.LEAVES , null );
			this.tell( { event: "leave" } );
		});
		this.leaves = null;
		if ( this.element !== old ) return;
		take( place );
		clearTimeout( this.covered );
		this.stopAll();
		this.port?.close();
		this.port = null;
		old.inert = true;
		old.classList.add( "is-old" );
		this.old = old;
		this.hadFocus = document.activeElement === old;
		this.add( this.source , old.title );
	},

	uncover() {
		clearTimeout( this.covered );
		this.element?.classList.remove( "is-covered" );
		this.old?.remove();
		this.old = null;
	},

	close() {
		clearTimeout( this.covered );
		this.stopAll();
		this.port?.close();
		this.element?.remove();
		this.old?.remove();
		this.leaves?.( null );
		this.saved?.();
		Object.assign( this , { hasUnsaved: false , element: null , locked: null , old: null , port: null , greet: null , answer: null , press: null , allow: "" } );
		document.body.classList.remove( "has-page" );
	},

	// save lets the page save what is not saved yet.
	async save() {
		if ( !this.hasUnsaved ) return;
		await new Promise( ( resolve ) => {
			this.saved = resolve;
			setTimeout( resolve , this.SAVES );
			this.tell( { event: "save" } );
		});
		this.saved = null;
	},

	// stopAll is for when nobody waits for an answer any more.
	stopAll() {
		for ( const stop of this.requests.values() ) stop.abort();
		this.requests = new Map();
	},

	// hear takes only the page's word that it is ready. A page that loads again
	// says so again, and gets a new channel in place of the old one.
	hear( event ) {
		if ( !this.locked || event.source !== this.locked.contentWindow || event.origin !== "null" ) return;
		if ( event.data?.host !== "ready" ) return;
		this.stopAll();
		this.port?.close();
		const { port1: port , port2: theirs } = new MessageChannel();
		const { answer , requests } = this;
		port.onmessage = async ( { data } ) => {
			if ( typeof data !== "object" || data === null ) return;
			if ( data.drawn === true ) this.uncover();
			if ( "place" in data ) this.leaves?.( data.place );
			if ( typeof data.shortcut === "string" ) this.press?.( data.shortcut );
			if ( typeof data.unsaved === "boolean" ) {
				this.hasUnsaved = data.unsaved;
				if ( !data.unsaved ) this.saved?.();
			}
			// The page does not need the answer to this one any more.
			requests.get( data.stop )?.abort( this.ASKED );
			if ( typeof data.id !== "number" ) return;
			const { id } = data;
			const stop = new AbortController();
			requests.set( id , stop );
			const envelope = await answer( data , ( progress ) => port.postMessage( { id , progress } ) , stop.signal );
			if ( requests.get( id ) === stop ) requests.delete( id );
			port.postMessage( { ...envelope , id } );
		};
		this.port = port;
		this.hasUnsaved = false;
		// A locked page has no address that could be named here, so whatever is in
		// the frame gets this. It has nothing secret in it.
		event.source.postMessage( { ...this.greet() , host: "start" } , "*" , [ theirs ] );
		// Keys go to the page from the start, unless someone is using the bar.
		// What led here can have the keys for a moment longer, although it is hidden already.
		const at = document.activeElement;
		if ( !at || at === document.body || at.getClientRects().length === 0 || this.hadFocus ) this.take();
		this.hadFocus = false;
	},

	take() {
		this.element?.focus();
		if ( this.locked !== this.element ) this.locked?.focus();
	},

	// focus gives the keys to the page, and then does `work`. Firefox does not do that while it
	// still handles a key.
	focus( work ) {
		setTimeout( () => {
			this.take();
			work?.();
		});
	},

	tell( message ) {
		this.port?.postMessage( message );
	},
};
