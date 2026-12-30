// An app that runs elsewhere, such as in a browser extension, asks for a key of its own. It opened
// this address with the short name of the key that it made, so what the host says about that is
// checked against it. After that name is a proof, which goes over no network but in the sealed answer. So
// the client knows that the answer is from here.
const AllowClient = {
	HEADING: "clients.heading",
	PATH: "/_host/allow",
	isOwn: true,

	async show() {
		const [ id , proof ] = location.hash.slice( 1 ).split( "." );
		if ( !id || !proof ) return [ this.said( "clients.nothing" ) ];
		let asked;
		try {
			asked = await Transport.send( "clients.look" , { id } );
		} catch ( error ) {
			if ( error.code === "not_found" ) return [ this.said( "clients.over" ) ];
			throw error;
		}
		const key = Crypt.fromBase64( asked.public );
		// The host, or somebody on the way, wants it sealed for another one.
		if ( Crypt.fingerprint( key ) !== id ) return [ this.said( "clients.wrong" , "alert alert-danger mb-0" ) ];
		await Called.hearOwn( asked.accounts );
		if ( asked.accounts.length === 0 ) return [ this.said( "clients.no_account" ) ];
		return [ this.form( { id , key , proof } , asked ) ];
	},

	said( name , look = "mb-0" ) {
		return Build.card( "" , Build.line( Text.get( name ) , look ) );
	},

	// done says how it ended, and forgets what the address says.
	done( place , name , values ) {
		history.replaceState( null , "" , location.pathname );
		place.replaceWith( Build.card( "" , Build.line( Text.get( name , values ) , "mb-0" ) ) );
		document.getElementById( "manage-heading" ).focus();
	},

	where( { origin } ) {
		if ( !origin ) return Text.get( "clients.program" );
		return /^(chrome|moz)-extension:/u.test( origin ) ? Text.get( "clients.extension" ) : origin;
	},

	form( client , asked ) {
		const { id } = client;
		const { accounts } = asked;
		const who = Build.select( accounts.map( ( one ) => [ one.id , `${one.name} · ${one.instance}` ] ) , accounts[ 0 ].id );
		const picked = new Map();
		const place = Build.make( "div" );
		const own = () => accounts.find( ( one ) => one.id === who.value );
		const draw = () => {
			const [ { collections , lambdas } ] = own().apps;
			picked.clear();
			const fields = Object.entries( collections ).map( ( [ name , writes ] ) => {
				picked.set( name , writes ? "write" : "read" );
				const select = Build.select( [ "no" , "read" , ...writes ? [ "write" ] : [] ].map( ( one ) => [ one , Text.get( `api_keys.can_${one}` ) ] ) , picked.get( name ) );
				select.addEventListener( "change" , () => picked.set( name , select.value ) );
				return Build.field( name , select );
			});
			const part = ( heading , inside ) => inside.length > 0 && Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( heading ) ) , ...inside );
			place.replaceChildren( ...[ part( "collections.heading" , fields ) , part( "api_keys.lambdas" , lambdas.map( ( name ) => Build.line( name , "mb-1" ) ) ) ].filter( Boolean ) );
		};
		who.addEventListener( "change" , draw );
		draw();
		const names = { client: asked.name , app: asked.app };
		const yes = Build.button( Text.get( "clients.yes" ) , async () => {
			const chosen = Object.fromEntries( [ ...picked ].filter( ( [ , can ] ) => can !== "no" ).map( ( [ name , can ] ) => [ name , can === "write" ] ) );
			const isGranted = await this.allow( client , own() , { collections: chosen } );
			this.done( card , isGranted ? "clients.done" : "clients.done_closed" , names );
		} , "btn-primary" );
		const no = Build.button( Text.get( "clients.no" ) , async () => {
			await Transport.send( "clients.refuse" , { id } );
			this.done( card , "clients.refused" , names );
		});
		const card = Build.card( "",
			Build.line( Text.get( "clients.body" , names ) , "mb-3" ),
			Build.make( "p" , "fs-2 font-monospace mb-3" , Crypt.code( id ) ),
			Build.line( Text.get( "clients.same_code" ) , "mb-3" ),
			Build.line( Text.get( "clients.runs" , { place: this.where( asked ) } ) , "mb-3" ),
			accounts.length > 1 && Build.field( Text.get( "clients.account" ) , who ),
			place,
			Build.line( Text.get( "clients.lasts" ) , "mb-3" ),
			Build.buttons( yes , no ),
		);
		return card;
	},

	// allow makes the key and leaves it for the client, sealed. It says whether the key can open what
	// only devices can read.
	async allow( { id , key: publicKey , proof } , account , opens ) {
		await Called.sureOwn( [ account ] );
		const made = await ApiKeys.make( { client: id , accounts: [ account.id ] , ...opens } );
		const isGranted = await ApiKeys.grant( made , [ account ] , "ticked" , opens );
		const inside = { address: location.origin , fingerprint: Crypt.fingerprint( Transport.hostKey() ) , key: made.key , proof };
		const sealed = Crypt.sealBox( publicKey , "client.key" , [ id ] , Crypt.utf8( JSON.stringify( inside ) ) );
		try {
			await Transport.send( "clients.give" , { id , sealed: Crypt.base64( sealed ) } );
		} catch ( error ) {
			await Transport.send( "api_keys.stop" , { id: made.id } );
			await Granting.stopped( [ account.id ] , made.id );
			throw error;
		}
		return isGranted;
	},
};
