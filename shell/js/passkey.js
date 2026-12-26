// Passkeys. One opens docs only if it gives the same secret each time, so it is asked twice
// before the host hears of it. Any other can still sign in, and the host then checks it itself. Every question needs a press of a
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
			simple: [ "passkey.simple" , "passkey.again_button" ],
			done: [ "passkey.done" , "passkey.more_button" ],
		}[ step ];
		this.step = step;
		document.getElementById( "passkey-text" ).textContent = Text.get( texts[ 0 ] );
		document.getElementById( "passkey-button" ).textContent = Text.get( texts[ 1 ] );
	},

	async next() {
		switch ( this.step ) {
			case "first":
				this.first = ( await this.ask( this.made.id ) ).secret;
				return this.first ? this.go( "second" ) : this.saveSimple();
			case "second": return this.compare( ( await this.ask( this.made.id ) ).secret );
			default:
				this.made = await this.make();
				// Without the owner's list open there is nothing that it could open.
				return this.made.hasSecrets && Owner.isOpen ? this.go( "first" ) : this.saveSimple();
		}
	},

	async compare( second ) {
		const { first } = this;
		if ( !second || Crypt.base64( first ) !== Crypt.base64( second ) ) return this.saveSimple();
		await Owner.add( await Owner.holder( "passkey" , Text.get( "passkey.name" ) , first ) );
		Crypt.wipe( first , second );
		this.first = null;
		this.go( "done" );
		await this.added();
	},

	// saveSimple gives the host the passkey itself, for signing in only.
	async saveSimple() {
		const { said , handshake } = this.made;
		// Whatever comes next, this one is made and not asked for again.
		this.step = "make";
		if ( await Transport.handshake() !== handshake ) throw this.late();
		await Transport.send( "passkeys.add" , { ...said , name: Text.get( "passkey.name" ) } );
		this.go( "simple" );
		await this.added();
	},

	// late is for an answer to a connection that was replaced since.
	late() {
		return new HostError( 0 , { code: "passkey_late" , message: Text.get( "errors.passkey_late" ) , source: "browser" } );
	},

	// make makes a new passkey. The hash of the connection is what it signs, so what it says is
	// good for nobody else.
	async make() {
		const name = document.getElementById( "bar-name" ).textContent || Text.get( "host.name" );
		const handshake = await Transport.handshake();
		const made = await this.confirm( () => navigator.credentials.create( { publicKey: {
			rp: { id: location.hostname , name: Text.get( "host.name" ) },
			user: { id: Crypt.random( 16 ) , name , displayName: name },
			challenge: handshake,
			pubKeyCredParams: [ -8 , -7 ].map( ( alg ) => ( { type: "public-key" , alg } ) ),
			authenticatorSelection: { residentKey: "required" , requireResidentKey: true , userVerification: "required" },
			attestation: "none",
			extensions: { prf: {} },
		} } ) );
		const { clientDataJSON , attestationObject } = made.response;
		const data = made.response.getAuthenticatorData?.() ?? this.dataIn( new Uint8Array( attestationObject ) );
		const said = { client: this.text( clientDataJSON ) , data: this.text( data ) };
		return { id: new Uint8Array( made.rawId ) , said , handshake , hasSecrets: made.getClientExtensionResults().prf?.enabled !== false };
	},

	text( bytes ) {
		return Crypt.base64( new Uint8Array( bytes ) );
	},

	// dataIn finds the part that the host reads, for a browser that does not give it by itself. It
	// is the text of bytes after the name authData, with its length before it.
	dataIn( all ) {
		const name = Crypt.utf8( "authData" );
		const at = all.findIndex( ( _ , at ) => name.every( ( byte , next ) => all[ at + next ] === byte ) ) + name.length;
		const [ start , size ] = all[ at ] === 0x58 ? [ at + 2 , all[ at + 1 ] ] : [ at + 3 , all[ at + 1 ] << 8 | all[ at + 2 ] ];
		return all.slice( start , start + size );
	},

	// ask gives the secret of one passkey, or of whichever the person picks, and what it signed.
	// The secret is null if that one has none.
	async ask( id = null ) {
		const handshake = await Transport.handshake();
		const found = await this.confirm( () => navigator.credentials.get( { publicKey: {
			rpId: location.hostname,
			challenge: handshake,
			allowCredentials: id ? [ { type: "public-key" , id } ] : [],
			userVerification: "required",
			extensions: { prf: { eval: { first: Crypt.utf8( this.TEXT ) } } },
		} } ) );
		const secret = found.getClientExtensionResults().prf?.results?.first;
		const { clientDataJSON , authenticatorData , signature } = found.response;
		const said = { passkey: this.text( found.rawId ) , client: this.text( clientDataJSON ) , data: this.text( authenticatorData ) , signature: this.text( signature ) };
		return { secret: secret?.byteLength === 32 ? new Uint8Array( secret ) : null , said , handshake };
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
