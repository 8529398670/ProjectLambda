// Reporting a problem. The person sees all that is sent, and nothing of a doc is in it.
const Reports = {
	// How many errors are remembered, and how long a text and a picture can be.
	MOST_ERRORS: 10,
	LONGEST: 4000,
	LARGEST: 1_000_000,
	// The longest side of a picture, in pixels.
	LONGEST_SIDE: 1600,
	// Those that say nothing about a problem.
	QUIET: new Set( [ "nothing_to_undo" , "nothing_to_redo" , "not_signed_in" ] ),
	// Where the shell says what went wrong.
	PLACES: [ "problem" , "history-problem" , "sharing-problem" , "waiting-problem" , "shortcuts-problem" ],

	// The last ones, each as its code and the ID of the request.
	errors: [],

	start() {
		document.getElementById( "bar-report" ).addEventListener( "click" , () => this.open().catch( ( error ) => Screen.explain( error ) ) );
		for ( const id of this.PLACES ) {
			const button = Build.make( "button" , "btn btn-link btn-sm shell-report" , Text.get( "reports.button" ) );
			button.type = "button";
			button.addEventListener( "click" , () => this.open().catch( ( error ) => Screen.explain( error ) ) );
			document.getElementById( id ).after( button );
		}
	},

	// heard takes the envelope of every request.
	heard( { error , request_id } ) {
		if ( !error || this.QUIET.has( error.code ) ) return;
		this.errors.push( `${error.code} ${request_id}` );
		if ( this.errors.length > this.MOST_ERRORS ) this.errors.shift();
	},

	// around gives what the shell adds. An address inside of an app can have something of a doc that
	// the host cannot read.
	async around( page ) {
		const isPlain = !page || await Page.isAllPlain( page );
		const path = page && !isPlain ? page.base || "/" : location.pathname;
		const versions = page ? [ `${page.repo} ${page.version}` , ...( page.lambdas ?? [] ).map( ( { name , version } ) => `${name} ${version}` ) ] : [];
		return { isPlain , sent: { ...page && { app: page.app.id } , link: location.origin + path , browser: navigator.userAgent.slice( 0 , 300 ) , versions: versions.slice( 0 , 50 ) , errors: [ ...this.errors ] } };
	},

	async open() {
		const page = Page.current;
		const { isPlain , sent } = await this.around( page );
		const places = page ? [ page.instance ] : ( await Transport.send( "accounts.list" ) ).items.filter( ( { is_over } ) => !is_over ).map( ( { instance } ) => instance );
		const all = [ ...new Map( places.map( ( { id , name } ) => [ id , [ id , name ] ] ) ).values() ];
		const place = Build.select( all , all[ 0 ]?.[ 0 ] ?? "" );
		const message = Object.assign( Build.area( "" , 4 ) , { required: true , maxLength: this.LONGEST , spellcheck: true } );
		message.classList.remove( "shell-code" );
		const file = Object.assign( Build.input( "" , "file" ) , { accept: "image/*" } );
		const shown = Build.make( "div" , "shell-report-picture" );
		let picture = null;
		file.addEventListener( "change" , async () => {
			const [ chosen ] = file.files;
			const problem = document.getElementById( "panel-problem" );
			problem.textContent = "";
			picture = null;
			shown.replaceChildren();
			if ( !chosen ) return;
			try {
				const made = await this.shrink( chosen );
				if ( file.files[ 0 ] !== chosen ) return;
				picture = made;
				shown.replaceChildren( this.picture( made ) );
			} catch ( error ) {
				console.warn( error );
				file.value = "";
				problem.textContent = Text.get( "reports.no_picture" );
			}
		});
		const details = [
			page && Text.get( "reports.app" , { app: page.app.name } ),
			Text.get( "reports.link" , { link: sent.link } ),
			Text.get( "reports.browser" , { browser: sent.browser } ),
			...this.parts( sent.versions , sent.errors ),
		].filter( Boolean );
		return Panel.show( Text.get( "reports.button" ) , Panel.form( Text.get( "reports.send" ) , async () => {
			await Transport.send( "reports.send" , { ...sent , instance: place.value , message: message.value , ...picture && { picture } } );
			Panel.close();
			document.getElementById( "manage-said" ).show( Text.get( "reports.sent" ) );
		},
			Build.field( Text.get( "reports.message" ) , message , Text.get( "reports.who" ) ),
			!isPlain && Build.make( "p" , "alert alert-warning" , Text.get( "reports.sealed" ) ),
			all.length > 1 && Build.field( Text.get( "instances.one" ) , place ),
			Build.field( Text.get( "reports.picture" ) , file ),
			shown,
			Build.make( "h3" , "h6" , Text.get( "reports.also" ) ),
			Build.code( details.join( "\n" ) ),
		));
	},

	parts( versions , errors ) {
		return [
			versions.length > 0 && Text.get( "reports.versions" , { versions: versions.join( ", " ) } ),
			errors.length > 0 && Text.get( "reports.errors" , { errors: errors.join( ", " ) } ),
		].filter( Boolean );
	},

	picture( made ) {
		const image = document.createElement( "img" );
		image.alt = Text.get( "reports.picture_alt" );
		image.src = `data:image/jpeg;base64,${made.replaceAll( "-" , "+" ).replaceAll( "_" , "/" )}`;
		return image;
	},

	// shrink makes a JPEG of a picture that is small enough, and leaves out where it was taken.
	async shrink( file ) {
		const image = await createImageBitmap( file );
		const canvas = document.createElement( "canvas" );
		for ( let side = this.LONGEST_SIDE; side > 100; side *= 0.7 ) {
			const part = Math.min( 1 , side / Math.max( image.width , image.height ) );
			canvas.width = Math.max( 1 , Math.round( image.width * part ) );
			canvas.height = Math.max( 1 , Math.round( image.height * part ) );
			const context = canvas.getContext( "2d" );
			// A JPEG has nothing that can be seen through.
			context.fillStyle = "#ffffff";
			context.fillRect( 0 , 0 , canvas.width , canvas.height );
			context.drawImage( image , 0 , 0 , canvas.width , canvas.height );
			const blob = await new Promise( ( resolve ) => { canvas.toBlob( resolve , "image/jpeg" , 0.8 ); } );
			if ( blob && blob.size <= this.LARGEST ) return Crypt.base64( new Uint8Array( await blob.arrayBuffer() ) );
		}
		throw new Error( "The picture cannot be made small enough." );
	},
};

// The Reports screen, for the admins of an instance and the owner.
const ReportList = {
	HEADING: "reports.heading",
	// How much of a text the list shows, in characters.
	SHOWN: 200,

	async show() {
		const { items } = await Transport.send( "reports.list" );
		const row = ( one ) => Build.row( {
			icon: one.closed ? "check2-circle" : "flag",
			name: [ ...one.message ].slice( 0 , this.SHOWN ).join( "" ),
			details: [ [ one.name , one.app , one.instance?.name , Build.time( one.at ) ].filter( Boolean ).join( " · " ) , one.answers.length > 0 && Text.get( "reports.answers" , { count: one.answers.length } ) ],
			open: () => Manage.enter( () => this.one( one ) ),
		});
		const [ open , closed ] = [ false , true ].map( ( isClosed ) => items.filter( ( one ) => Boolean( one.closed ) === isClosed ).map( row ) );
		return [
			Build.card( "" , Build.rows( open , Text.get( "reports.none" ) ) ),
			closed.length > 0 && Build.card( Text.get( "reports.closed" ) , Build.rows( closed , "" ) ),
		];
	},

	async one( one ) {
		const answer = Object.assign( Build.area( "" , 3 ) , { maxLength: Reports.LONGEST , spellcheck: true } );
		answer.classList.remove( "shell-code" );
		const send = async ( closes ) => {
			const text = answer.value.trim();
			if ( !text && !closes ) return answer.focus();
			await Transport.send( "reports.answer" , { id: one.id , ...text && { text } , ...closes && { closes } } );
			Manage.leave( Text.get( closes ? "reports.is_closed" : "reports.answered" ) );
		};
		const errors = one.errors.map( ( { code , request } ) => Build.row( { icon: "exclamation-circle" , name: code , details: [ request ] , buttons: [ request && Build.button( Text.get( "reports.find" ) , () => ErrorList.find( one.instance , request ) ) ] } ) );
		const picture = one.has_picture && Reports.picture( ( await Transport.send( "reports.picture" , { id: one.id } ) ).picture );
		const message = Build.make( "p" , "shell-said" , one.message );
		return [
			Text.get( "reports.from" , { name: one.name } ),
			Build.card( "" , message , picture && Build.make( "div" , "shell-report-picture" , picture ) , Build.line( [ one.app , one.instance?.name , Build.time( one.at ) ].filter( Boolean ).join( " · " ) ) ),
			Build.card( Text.get( "reports.around" ),
				Build.code( [ Text.get( "reports.link" , { link: one.link } ) , Text.get( "reports.browser" , { browser: one.browser } ) , ...Reports.parts( one.versions , [] ) ].join( "\n" ) ),
				errors.length > 0 && Build.make( "h3" , "h6 mt-3" , Text.get( "errors_list.before" ) ),
				errors.length > 0 && Build.rows( errors , "" ),
			),
			one.answers.length > 0 && Build.card( Text.get( "reports.said" ) , Build.rows( one.answers.map( ( { by , at , text } ) => Build.row( { icon: "chat-left-text" , name: text , details: [ `${by} · ${Build.time( at )}` ] } ) ) , "" ) ),
			!one.closed && Build.card( Text.get( "reports.answer" ) , Build.field( Text.get( "reports.answer_text" , { name: one.name } ) , answer ) , Build.buttons( Build.button( Text.get( "reports.answer" ) , () => send( false ) , "btn-primary" ) , Build.button( Text.get( "reports.close" ) , () => send( true ) ) ) ),
		];
	},
};
