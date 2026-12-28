// The icon on a home screen. An iPhone or iPad gives the app behind it cookies of its own, and opens
// links in the browser and never there. So its manifest has a sign-in that works once.
const HomeScreen = {
	HEADING: "home_screen.heading",
	isOwn: true,

	// How large the picture is, in pixels, and how much of it the sign in it takes. Android cuts
	// off the corners, and what is in the middle stays.
	SIZE: 512,
	SIGN: 0.5,

	// Where it is kept that somebody does not want to see the card on Home.
	LATER: "home_screen",

	// isApple says whether notifications need an icon here.
	get isApple() {
		return [ "iPhone" , "iPad" ].includes( Device.system() );
	},

	start() {
		document.getElementById( "account-icon" ).hidden = Device.isIcon();
		document.getElementById( "home-icon-later" ).addEventListener( "click" , () => {
			localStorage.setItem( this.LATER , "later" );
			this.offer();
		});
	},

	// offer shows the card on Home where the host works only half without an icon.
	offer() {
		document.getElementById( "home-icon" ).hidden = Device.isIcon() || !this.isApple || localStorage.getItem( this.LATER ) !== null;
	},

	async show() {
		if ( Device.isIcon() ) return [ Build.card( "" , Build.line( Text.get( "home_screen.is_icon" ) ) ) ];
		if ( document.querySelector( 'link[rel="manifest"]' ) ) {
			location.reload();
			return [];
		}
		const turn = Shell.turn;
		const app = Shell.main ? ( await this.appHere() ) : null;
		const { start , expires_at } = await Transport.send( "session.new_icon" , { picture: await this.draw( app ) } );
		this.name( `/_host/manifest.json?start=${start}` , `/_host/icon.png?start=${start}` );
		// A new one is made while the steps are still there, so what they add always works.
		setTimeout( () => { if ( turn === Shell.turn && location.pathname === "/_host/home-screen" ) location.reload(); } , Math.max( new Date( expires_at ) - Date.now() - 60_000 , 60_000 ) );
		const system = this.isApple ? "apple" : Device.system() === "Android" ? "android" : "other";
		const steps = Build.make( "ol" , "mb-0" , ...[ 1 , 2 , 3 ].map( ( step ) => Build.make( "li" , "mb-2" , Text.get( `home_screen.${system}_${step}` ) ) ) );
		const time = new Date( expires_at ).toLocaleTimeString( [] , { hour: "numeric" , minute: "2-digit" } );
		return [
			Build.card( Text.get( "home_screen.steps" ) , Build.line( Text.get( app ? "home_screen.body_app" : "home_screen.body" , { name: app?.name ?? "" } ) , "mb-3" ) , steps , Build.line( Text.get( "home_screen.ends" , { time } ) ) ),
			await this.docs(),
		];
	},

	// docs has a link that opens end-to-end docs, to paste in the new app. It is made before the
	// button is pressed, because Safari copies only what is there then.
	async docs() {
		const link = await this.link();
		if ( !link ) return Build.card( Text.get( "home_screen.docs" ) , Build.line( Text.get( "home_screen.docs_closed" ) ) );
		const field = Object.assign( Build.input( link ) , { readOnly: true } );
		field.classList.add( "shell-link" );
		field.addEventListener( "focus" , () => field.select() );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , link , field ) );
		return Build.card( Text.get( "home_screen.docs" ) , Build.line( Text.get( Shell.main ? "home_screen.docs_body_app" : "home_screen.docs_body" ) , "mb-3" ) , Build.field( Text.get( "account.device_link" ) , field ) , Build.buttons( copy ) );
	},

	// link gives nothing if this browser cannot open the docs itself.
	async link() {
		if ( Shell.main ) {
			const input = await AppKeys.forLink();
			if ( !input ) return "";
			const { link } = await Transport.send( "session.new_app_link" , { address: location.origin , ...input.input } );
			return SignIn.write( location.origin , link , input.key );
		}
		await Owner.open();
		if ( !Owner.isOpen ) return "";
		await Owner.catchUp();
		const { key , input } = Owner.forLink();
		return SignIn.write( location.origin , ( await Transport.send( "session.new_link" , input ) ).link , key );
	},

	async appHere() {
		const { result , status , error } = await Page.ask( "/" );
		if ( error ) throw new HostError( status , error );
		return result.app;
	},

	// name tells the browser what to add. Safari reads the first manifest that a page has and never
	// another, so the shell has none before this.
	name( manifest , picture ) {
		document.head.append( Object.assign( document.createElement( "link" ) , { rel: "manifest" , href: manifest } ) );
		document.querySelector( 'link[rel="apple-touch-icon"]' ).href = picture;
	},

	// draw makes the picture, as a PNG in base64: the sign of the app on its color, or that of the
	// host. Phones round the corners themselves.
	async draw( app ) {
		const canvas = Object.assign( document.createElement( "canvas" ) , { width: this.SIZE , height: this.SIZE } );
		const pen = canvas.getContext( "2d" );
		if ( app ) await this.drawSign( pen , app ); else await this.drawHost( pen );
		return canvas.toDataURL( "image/png" ).split( "," )[ 1 ];
	},

	async drawHost( pen ) {
		const picture = new Image();
		picture.src = "/_host/shell/icon.png";
		await picture.decode();
		pen.drawImage( picture , 0 , 0 , this.SIZE , this.SIZE );
	},

	async drawSign( pen , { icon , color } ) {
		const back = color ?? getComputedStyle( document.documentElement ).getPropertyValue( "--host-accent" ).trim();
		pen.fillStyle = back;
		pen.fillRect( 0 , 0 , this.SIZE , this.SIZE );
		const sign = Build.icon( icon ?? "app" );
		document.body.append( sign );
		const text = getComputedStyle( sign , "::before" ).content.replaceAll( '"' , "" );
		sign.remove();
		pen.font = `${this.SIZE * this.SIGN}px bootstrap-icons`;
		await document.fonts.load( pen.font , text );
		pen.fillStyle = Home.isLight( back ) ? "#000000" : "#ffffff";
		pen.textAlign = "center";
		pen.textBaseline = "alphabetic";
		// In the middle of what is drawn, and not of the line of text.
		const { actualBoundingBoxAscent: above , actualBoundingBoxDescent: below , actualBoundingBoxLeft: left , actualBoundingBoxRight: right } = pen.measureText( text );
		pen.fillText( text , ( this.SIZE + left - right ) / 2 , ( this.SIZE + above - below ) / 2 );
	},

	// begin is what an icon opens with, each time. Only the first one signs in, and nothing is said
	// about the others. It gives false if somebody is here or that did not work. In a browser it
	// does nothing: nobody presses a button here, so a link that was sent to somebody would sign
	// them in as someone else.
	async begin( start ) {
		if ( !Device.isIcon() || await Device.read() ) return false;
		let used;
		try {
			used = await Second.send( "links.use" , { link: start , device: await Device.make() } );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
		}
		if ( !used ) return false;
		// The manifest came through others, so nothing has proved the host yet.
		if ( used.app ) await SignIn.useAppLink( used , "" , null , { taken: true } ); else {
			await SignIn.keepTaken();
			await SignIn.go( used.next );
		}
		return true;
	},
};
