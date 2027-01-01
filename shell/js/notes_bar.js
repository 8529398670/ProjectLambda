// What everybody is told below the bar of each screen: announcements, and maintenance that is
// planned or goes on. While that goes on, what a person changes waits in this browser.
const NotesBar = {
	lines: new Set(),

	// take shows what the host says of them now.
	take( { notes , maintenance } ) {
		const lines = new Set();
		const put = ( name , text , { id , mark } ) => {
			lines.add( name );
			const close = async () => {
				await Transport.send( "notes.close" , { id , mark } );
				Notices.put( name , "" );
			};
			Notices.put( name , text , "history.close" , close );
		};
		for ( const { id , text , instance , mark } of notes ) put( `note ${id}` , instance ? Text.get( "notes.of_instance" , { instance , text } ) : text , { id , mark } );
		// While it is closed a whole screen says so.
		const isShut = maintenance?.stage === "on" && maintenance.mode === "closed" && !maintenance.passes;
		if ( maintenance && !maintenance.is_closed && !isShut ) put( "maintenance" , this.textOf( maintenance ) , maintenance );
		for ( const name of this.lines ) if ( !lines.has( name ) ) Notices.put( name , "" );
		this.lines = lines;
		Maintenance.take( maintenance );
	},

	// textOf says when it is, on the clock of whoever reads it.
	textOf( { stage , mode , starts , ends , passes } ) {
		const times = { starts: Build.time( starts ) , ends: Build.time( ends ) };
		const isClosed = mode === "closed";
		if ( stage === "on" ) return Text.get( passes ? "maintenance.on_owner" : "maintenance.on_read_only" , times );
		if ( stage === "soon" ) return Text.get( isClosed ? "maintenance.soon_closed" : "maintenance.soon_read_only" , times );
		return Text.get( isClosed ? "maintenance.planned_closed" : "maintenance.planned_read_only" , times );
	},
};

// Whether the host is being worked on. That goes by what the host says and not by the clock of this
// browser, which can be wrong.
const Maintenance = {
	// The errors that say so.
	CODES: new Set( [ "read_only_now" , "closed_now" ] ),
	// A notice that goes up this long before it begins, in milliseconds.
	SOON: 15 * 60 * 1000,
	// How much later than a time the host is asked, so that it is over there too.
	LATER: 1000,
	// The longest time that a browser can wait for.
	LONGEST: 2 ** 31 - 1,

	found: null,
	timer: 0,
	isTurned: false,

	start() {
		document.getElementById( "closed-again" ).addEventListener( "click" , ( { currentTarget } ) => Screen.busy( currentTarget , () => Shell.open() ) );
	},

	// isOn says whether it goes on for whoever is here. The owner goes on as usual.
	get isOn() {
		return this.found?.stage === "on" && !this.found.passes;
	},

	get isClosed() {
		return this.isOn && this.found.mode === "closed";
	},

	get isShown() {
		return !document.getElementById( "screen-closed" ).hidden;
	},

	take( found ) {
		const wasOn = this.isOn;
		this.found = found;
		clearTimeout( this.timer );
		if ( found ) {
			const times = [ Date.parse( found.starts ) - this.SOON , Date.parse( found.starts ) , Date.parse( found.ends ) ];
			const next = times.find( ( time ) => time > Date.now() );
			if ( next ) this.timer = setTimeout( () => Bell.ask() , Math.min( next - Date.now() + this.LATER , this.LONGEST ) );
		}
		if ( wasOn === this.isOn ) return;
		Waiting.show();
		// Not all browsers send at once what waited.
		if ( wasOn ) Waiting.sendSoon( Math.random() * Waiting.SPREAD );
	},

	// heard takes an error, and says whether it is one of these. The host is asked for the rest.
	heard( error ) {
		if ( !this.CODES.has( error?.code ) || error.source !== "host" ) return false;
		if ( !this.isOn ) {
			this.take( { ...this.found , stage: "on" , passes: false , mode: error.code === "closed_now" ? "closed" : "read_only" , starts: new Date().toISOString() , ends: error.details?.ends ?? new Date( Date.now() + 60_000 ).toISOString() } );
			Bell.ask();
		}
		return true;
	},

	// show is the screen for while the host is closed.
	show() {
		document.getElementById( "bar" ).hidden = true;
		document.getElementById( "closed-body" ).textContent = Text.get( "maintenance.closed_body" , { time: Build.time( this.found.ends ) } );
		Screen.show( "closed" );
	},

	// turn opens what belongs on the screen now. Whoever keeps a page open because something in it is
	// not saved is not asked again.
	turn() {
		const isDone = this.isClosed === this.isShown || this.isClosed && this.isTurned;
		this.isTurned = this.isClosed;
		if ( !isDone ) Shell.open();
	},
};
