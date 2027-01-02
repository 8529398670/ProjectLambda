// Whether the person has pressed something in a page. The browser says only that someone
// pressed something in the window, for a while, and a press in a dialog of the shell is one
// too. So this watches for the start of that while, and what the shell saw itself pressed
// then is not the page's. A second press in the page within that while cannot be seen, and the
// word of the page for it would be worth nothing.
const Press = {
	// How often it looks, in milliseconds.
	EVERY: 100,
	// How long a browser says that there was a press, in milliseconds, and a little more.
	LASTS: 5100,

	isActive: false,
	// When the shell last saw a press of its own, and when it last looked.
	ownAt: -Infinity,
	lookedAt: 0,
	// When it last saw one of the page.
	pageAt: -Infinity,
	// Whether a press of the page is not used yet, and how many there were.
	isFree: false,
	count: 0,

	start() {
		for ( const name of [ "pointerdown" , "pointerup" , "touchend" , "keydown" , "click" ] ) {
			addEventListener( name , ( event ) => { if ( event.isTrusted ) this.ownAt = performance.now(); } , true );
		}
		setInterval( () => this.look() , this.EVERY );
	},

	look() {
		const isActive = navigator.userActivation?.isActive ?? false;
		if ( isActive && !this.isActive && this.ownAt < this.lookedAt ) {
			this.isFree = true;
			this.pageAt = performance.now();
			this.count++;
		}
		if ( !isActive ) this.isFree = false;
		this.isActive = isActive;
		this.lookedAt = performance.now();
	},

	// use gives true for a press of the page that nothing has used yet, and then it is used.
	use() {
		this.look();
		const isFree = this.isFree;
		this.isFree = false;
		return isFree;
	},

	// wait is the same, but it also finds a press that came soon after another one. The browser tells
	// them apart only by how long it says that there was one, so this can take as long as that.
	async wait() {
		if ( this.use() ) return true;
		const until = performance.now() + 2 * this.LASTS;
		while ( this.isActive && performance.now() < until ) {
			if ( performance.now() > Math.max( this.ownAt , this.pageAt ) + this.LASTS ) {
				this.pageAt = performance.now();
				return true;
			}
			await new Promise( ( resolve ) => { setTimeout( resolve , this.EVERY ); } );
			if ( this.use() ) return true;
		}
		return false;
	},
};

// What a page can ask the shell to do in the window. A dialog and a question about a file have
// the name of the app over them, whatever the page writes.
const Dialogs = {
	// How long the texts of a page can be.
	MOST: 2000,
	MOST_ON_BUTTON: 30,
	// After so many dialogs of a page without a press in it, they have a button to leave.
	IN_A_ROW: 3,

	async answer( page , { verb , input } , signal ) {
		try {
			const work = {
				"page.say": "say",
				"page.ask": "ask",
				"page.ask_text": "askText",
				"page.save_file": "saveFile",
				"page.announce": "announce",
				"page.bar": "bar",
				"page.back": "back",
				"page.forward": "forward",
				"page.shortcuts": "shortcuts",
				"page.undo": "undo",
				"page.redo": "redo",
				"page.history": "history",
				"page.step": "addStep",
				"page.waiting": "waiting",
				"page.listen": "listen",
				"page.report": "report",
				"page.ask_access": "askAccess",
				"page.copies": "copies",
			}[ verb ];
			return { status: 200 , request_id: Transport.newId() , result: await this[ work ]( page , Fields.isObject( input ) ? input : {} , signal ) };
		} catch ( error ) {
			return Docs.failed( page , error , true );
		}
	},

	announce( page , input ) {
		if ( page === Page.current ) Screen.announce( this.text( input , "text" ) );
		return {};
	},

	bar( page , { hidden } ) {
		if ( typeof hidden !== "boolean" ) throw Fields.wrong( "hidden" , "hidden must be true or false." );
		if ( page === Page.current ) Bar.hide( hidden );
		return {};
	},

	// Each opens over the page, and the person writes and sends it.
	async report( page ) {
		if ( page === Page.current ) await Reports.open();
		return {};
	},

	async copies( page , input ) {
		if ( Page.isShown( page ) ) await Copies.openFor( page , input );
		return {};
	},

	askAccess: ( page ) => page === Page.current ? Asking.open() : {},

	waiting: ( page ) => ( { items: Waiting.list( page ) } ),
	back: ( page ) => Dialogs.step( page , -1 ),
	forward: ( page ) => Dialogs.step( page , 1 ),

	// step goes back or forward as the buttons in the bar do. This can lead out of the page, so
	// somebody has to have pressed something.
	step( page , by ) {
		if ( page !== Page.current || !navigator.userActivation?.isActive ) throw Docs.failure( 403 , "not_allowed" , "A page can go back or forward only after someone pressed something." );
		history.go( by );
		return {};
	},

	undo: ( page ) => Dialogs.take( page , "undo" ),
	redo: ( page ) => Dialogs.take( page , "redo" ),

	// The page may be loaded again before it has the answer.
	async take( page , direction ) {
		if ( page !== Page.current ) return { done: false };
		return { done: await Undo.press( direction , Undo.where( page ) ) };
	},

	history( page ) {
		if ( page === Page.current ) Past.open();
		return {};
	},

	addStep( page , input ) {
		if ( page === Page.current ) Undo.add( page , input );
		return {};
	},

	// listen is for a page that shows changes by itself: all of them with `on`, or with `watches`
	// those that it watches.
	listen( page , { on , watches } ) {
		if ( typeof on === "boolean" ) page.hears = on;
		if ( typeof watches === "boolean" ) page.watches = watches;
		if ( page.hears || page.watches ) Live.hideLine();
		return {};
	},

	shortcuts( page , input ) {
		if ( page !== Page.current ) throw Docs.failure( 401 , "key_expired" , "This page is not open any more." );
		return Shortcuts.answer( input );
	},

	// text reads one that the page gave, or gives the usual one.
	text( input , name , usual , most = this.MOST ) {
		const text = ( input[ name ] ?? null ) === null && usual !== undefined ? usual : Docs.text( input , name );
		if ( text.length > most ) throw Fields.wrong( name , `${name} can have ${most} characters at most.` );
		return text;
	},

	// show gives false to a page whose question went away.
	async show( page , text , yes , no , value , signal ) {
		Press.look();
		if ( page.pressesSeen !== Press.count ) Object.assign( page , { pressesSeen: Press.count , inARow: 0 } );
		const canLeave = page.inARow++ >= this.IN_A_ROW;
		const isWanted = () => page === Page.current && !page.isLeaving;
		const said = await Ask.show( Text.get( "ask.from_app" , { app: page.app.name } ) , text , yes , no , { value , isWanted , by: page , signal , canLeave } );
		return value === undefined ? said === true : said;
	},

	buttons( input ) {
		return [ this.text( input , "yes" , Text.get( "ask.yes" ) , this.MOST_ON_BUTTON ) , this.text( input , "no" , Text.get( "ask.no" ) , this.MOST_ON_BUTTON ) ];
	},

	async say( page , input , signal ) {
		await this.show( page , this.text( input , "text" ) , this.text( input , "yes" , Text.get( "ask.ok" ) , this.MOST_ON_BUTTON ) , "" , undefined , signal );
		return {};
	},

	async ask( page , input , signal ) {
		return { yes: await this.show( page , this.text( input , "text" ) , ...this.buttons( input ) , undefined , signal ) };
	},

	async askText( page , input , signal ) {
		return { text: await this.show( page , this.text( input , "text" ) , ...this.buttons( input ) , this.text( input , "value" , "" ) , signal ) };
	},

	// saveFile gives a file to the browser. Each press in the page is for one file. After
	// that, and for a page that nobody has pressed something in, the shell asks first, and a
	// yes is for that one file.
	async saveFile( page , input , signal ) {
		const isGiven = input.file instanceof Blob;
		const found = isGiven ? { blob: input.file , name: input.file.name ?? "file" } : await Files.get( page , { file: Docs.text( input , "file" ) } );
		const name = Files.name( input.name ?? found.name );
		const file = new File( [ found.blob ] , name , { type: Files.type( found.blob ) } );
		if ( page !== Page.current ) throw Docs.failure( 401 , "key_expired" , "This page is not open any more." );
		if ( Press.use() ) {
			const isSaved = await this.give( file );
			if ( isSaved !== null ) return { saved: isSaved };
		}
		const isYes = await this.show( page , Text.get( "ask.save" , { name } ) , Text.get( "ask.save_button" ) , Text.get( "ask.no" ) , undefined , signal );
		return { saved: isYes && await this.give( file ) === true };
	},

	// give is the share sheet on an iPhone, where a download is hard to find, and a download
	// anywhere else. It gives null if the browser wants a press first.
	async give( file ) {
		const isPhone = /iPhone|iPad/.test( navigator.userAgent ) || /Macintosh/.test( navigator.userAgent ) && navigator.maxTouchPoints > 1;
		if ( !isPhone || !navigator.canShare?.( { files: [ file ] } ) ) {
			this.download( file , file.name );
			return true;
		}
		try {
			await navigator.share( { files: [ file ] } );
			return true;
		} catch ( error ) {
			return error.name === "NotAllowedError" ? null : false;
		}
	},

	download( blob , name ) {
		const link = document.createElement( "a" );
		link.href = URL.createObjectURL( blob );
		link.download = name;
		// The shell follows links of its own, and this is none.
		link.addEventListener( "click" , ( event ) => event.stopPropagation() );
		document.body.append( link );
		link.click();
		link.remove();
		setTimeout( () => URL.revokeObjectURL( link.href ) , 60_000 );
	},
};
