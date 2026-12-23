// Passkeys. One is worth something here only if it gives the same secret each time,
// so it is asked twice before the host hears of it. Every question needs a press of a
// button, because Safari wants one.
const Passkey = {
	// What it makes its secret for.
	TEXT: "projectlambda",
	// What a press of the button does next.
	step: "make",
	made: null,
	first: null,
	added: null,

	start() {
		document.getElementById( "passkey-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.next() ) );
	},

	isPossible() {
		return typeof PublicKeyCredential === "function";
	},

	// show puts the steps of a new passkey somewhere. `added` runs once there is one.
	show( place , added ) {
		place.append( document.getElementById( "passkey-steps" ) );
		this.added = added;
		this.go( "make" );
	},

	// go says what comes next.
	go( step ) {
		const texts = {
			make: [ "passkey.body" , "passkey.button" ],
			first: [ "passkey.first" , "passkey.first_button" ],
			second: [ "passkey.second" , "passkey.second_button" ],
			cannot: [ "passkey.cannot" , "passkey.again_button" ],
			done: [ "passkey.done" , "passkey.more_button" ],
		}[ step ];
		this.step = step;
		document.getElementById( "passkey-text" ).textContent = Text.get( texts[ 0 ] );
		document.getElementById( "passkey-button" ).textContent = Text.get( texts[ 1 ] );
	},

	async next() {
		switch ( this.step ) {
			case "first":
				this.first = await this.ask( this.made );
				return this.go( this.first ? "second" : "cannot" );
			case "second": return this.compare( await this.ask( this.made ) );
			default:
				this.made = await this.make();
				return this.go( this.made ? "first" : "cannot" );
		}
	},

	async compare( second ) {
		const { first } = this;
		if ( !second || Crypt.base64( first ) !== Crypt.base64( second ) ) return this.go( "cannot" );
		await Owner.add( await Owner.holder( "passkey" , Text.get( "passkey.name" ) , first ) );
		Crypt.wipe( first , second );
		this.first = null;
		this.go( "done" );
		await this.added();
	},

	// make gives the ID of a new passkey, or null if it says that it has no secrets.
	async make() {
		const name = document.getElementById( "bar-name" ).textContent || Text.get( "host.name" );
		const made = await this.confirm( () => navigator.credentials.create( { publicKey: {
			rp: { id: location.hostname , name: Text.get( "host.name" ) },
			user: { id: Crypt.random( 16 ) , name , displayName: name },
			challenge: Crypt.random( 32 ),
			pubKeyCredParams: [ -8 , -7 , -257 ].map( ( alg ) => ( { type: "public-key" , alg } ) ),
			authenticatorSelection: { residentKey: "required" , requireResidentKey: true , userVerification: "required" },
			attestation: "none",
			extensions: { prf: {} },
		} } ) );
		return made.getClientExtensionResults().prf?.enabled === false ? null : new Uint8Array( made.rawId );
	},

	// ask gives the secret of one passkey, or of whichever the person picks. It is null
	// if that one has none.
	async ask( id = null ) {
		const found = await this.confirm( () => navigator.credentials.get( { publicKey: {
			rpId: location.hostname,
			challenge: Crypt.random( 32 ),
			allowCredentials: id ? [ { type: "public-key" , id } ] : [],
			userVerification: "required",
			extensions: { prf: { eval: { first: Crypt.utf8( this.TEXT ) } } },
		} } ) );
		const secret = found.getClientExtensionResults().prf?.results?.first;
		return secret?.byteLength === 32 ? new Uint8Array( secret ) : null;
	},

	// confirm runs what the browser asks the person about. They can always say no.
	async confirm( work ) {
		try {
			return await work();
		} catch ( error ) {
			console.warn( error );
			throw new HostError( 0 , { code: "passkey_not_used" , message: Text.get( "errors.passkey_not_used" ) , source: "browser" } );
		}
	},
};
