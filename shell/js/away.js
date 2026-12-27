// Whether the host can be reached. It goes by answers of the host and nothing else, because what
// the browser says about the network can be wrong.
const Away = {
	// How often the host is asked while it is away, and after how long a request without an answer
	// makes the shell look, in milliseconds.
	EVERY: 2000,
	SLOW: 4000,

	isAway: false,
	// Since when, and whether something in between answers in its place, as while it is updated.
	since: 0,
	isUpdating: false,
	// The look that runs, for everybody who wants to know at the same time.
	checking: null,
	// Who gives up on an answer once the host is away.
	racing: new Set(),
	// Who wants to hear of each change.
	listeners: new Set(),

	// heard takes the envelope of every request.
	heard( { error } ) {
		if ( error && this.isLost( error ) ) this.check();
	},

	// isLost says whether an error means that nobody knows what became of a request.
	isLost( { code , source } ) {
		return source === "browser" && [ "offline" , "unreachable" ].includes( code ) || source === "host" && code === "updating";
	},

	// check looks once, and gives whether the host is away.
	async check() {
		if ( this.isAway ) return true;
		this.checking ??= Updating.isBack().then( ( isThere ) => {
			this.checking = null;
			if ( !isThere ) this.leave();
			return !isThere;
		});
		return this.checking;
	},

	leave() {
		Object.assign( this , { isAway: true , since: Date.now() , isUpdating: Updating.hasAnswer } );
		for ( const stop of this.racing ) stop();
		this.tell();
		this.wait();
	},

	async wait() {
		do await new Promise( ( resolve ) => { setTimeout( resolve , this.EVERY ); } );
		while ( this.isAway && !await Updating.isBack() );
		this.back();
	},

	back() {
		if ( !this.isAway ) return;
		this.isAway = false;
		this.tell();
	},

	// look asks at once whether the host is still away, for something that cannot wait. It can be
	// back for a moment already.
	async look() {
		if ( this.isAway && await Updating.isBack() ) this.back();
		return this.isAway;
	},

	tell() {
		for ( const work of [ ...this.listeners ] ) work( this.isAway );
	},

	// until waits as long as the host is away, and not longer than `most`, in milliseconds.
	until( signal , most = Infinity ) {
		if ( !this.isAway || signal?.aborted ) return Promise.resolve();
		return new Promise( ( resolve ) => {
			const done = () => {
				if ( this.isAway && !signal?.aborted ) return;
				this.listeners.delete( done );
				signal?.removeEventListener( "abort" , done );
				resolve();
			};
			this.listeners.add( done );
			if ( most !== Infinity ) setTimeout( () => { this.listeners.delete( done ); resolve(); } , most );
			signal?.addEventListener( "abort" , done );
		});
	},

	// race waits for some work no longer than until the host is away. The work itself goes on.
	async race( work ) {
		if ( this.isAway ) throw this.error();
		let stop;
		const left = new Promise( ( _ , reject ) => { stop = () => reject( this.error() ); } );
		this.racing.add( stop );
		const timer = setInterval( () => this.check() , this.SLOW );
		try {
			return await Promise.race( [ work() , left ] );
		} finally {
			clearInterval( timer );
			this.racing.delete( stop );
		}
	},

	error() {
		return new HostError( 0 , { code: "offline" , message: Text.get( "errors.offline" ) , source: "browser" } );
	},
};
