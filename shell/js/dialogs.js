// What a page can ask the shell to show: a dialog, or a file to save. Every one of them has
// the name of the app over it, whatever the page writes.
const Dialogs = {
	// How long the texts of a page can be.
	MOST: 2000,
	MOST_ON_BUTTON: 30,

	async answer( page , { verb , input } ) {
		try {
			const work = { "page.say": "say" , "page.ask": "ask" , "page.ask_text": "askText" , "page.save_file": "saveFile" }[ verb ];
			return { status: 200 , request_id: Transport.newId() , result: await this[ work ]( page , Fields.isObject( input ) ? input : {} ) };
		} catch ( error ) {
			return Docs.failed( page , error , true );
		}
	},

	// text reads one that the page gave, or gives the usual one.
	text( input , name , usual , most = this.MOST ) {
		const text = ( input[ name ] ?? null ) === null && usual !== undefined ? usual : Docs.text( input , name );
		if ( text.length > most ) throw Fields.wrong( name , `${name} can have ${most} characters at most.` );
		return text;
	},

	show( page , text , yes , no , value ) {
		return Ask.show( Text.get( "ask.from_app" , { app: page.app.name } ) , text , yes , no , { value , isWanted: () => page === Page.current } );
	},

	buttons( input ) {
		return [ this.text( input , "yes" , Text.get( "ask.yes" ) , this.MOST_ON_BUTTON ) , this.text( input , "no" , Text.get( "ask.no" ) , this.MOST_ON_BUTTON ) ];
	},

	async say( page , input ) {
		await this.show( page , this.text( input , "text" ) , this.text( input , "yes" , Text.get( "ask.ok" ) , this.MOST_ON_BUTTON ) , "" );
		return {};
	},

	async ask( page , input ) {
		return { yes: await this.show( page , this.text( input , "text" ) , ...this.buttons( input ) ) };
	},

	async askText( page , input ) {
		return { text: await this.show( page , this.text( input , "text" ) , ...this.buttons( input ) , this.text( input , "value" , "" ) ) };
	},

	// saveFile gives a file to the browser. A page that nobody has just pressed something in
	// needs a yes first, and so does one whose file took long to arrive.
	async saveFile( page , input ) {
		const isGiven = input.file instanceof Blob;
		const found = isGiven ? { blob: input.file , name: input.file.name ?? "file" } : await Files.get( page , { file: Docs.text( input , "file" ) } );
		const name = Files.name( input.name ?? found.name );
		const file = new File( [ found.blob ] , name , { type: Files.type( found.blob ) } );
		if ( page !== Page.current ) throw Docs.failure( 401 , "key_expired" , "This page is not open any more." );
		const isPressed = navigator.userActivation?.isActive ?? false;
		if ( isPressed ) {
			const isSaved = await this.give( file );
			if ( isSaved !== null ) return { saved: isSaved };
		}
		const isYes = await this.show( page , Text.get( "ask.save" , { name } ) , Text.get( "ask.save_button" ) , Text.get( "ask.no" ) );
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
