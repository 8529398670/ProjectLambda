// Getting in: with a link, a passkey or the recovery key. Opening a link only looks
// at it. The button uses it, so a preview in a chat app cannot use it up.
const SignIn = {
	// What the button signs in with: a link, or the bytes of a recovery key.
	with: null,

	start() {
		// A link that is pasted goes on to another screen, where it says the same.
		const boxes = document.querySelectorAll( ".shell-shared input" );
		for ( const box of boxes ) {
			box.addEventListener( "change" , () => this.share( box.checked ) );
		}
		document.getElementById( "paste-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			const field = document.getElementById( "paste-link" );
			const found = this.read( field.value );
			// A link that somebody shared opens a page of this host, and of no other.
			const shared = this.readShared( field.value );
			if ( shared ) return location.assign( shared );
			if ( !found ) return Screen.problem( Text.get( "signed_out.not_a_link" ) );
			if ( Shell.main && found.recovery !== undefined ) return Screen.problem( Text.get( "pass.only_links" ) );
			// What ends with a new recovery key begins on a page of its own, as when the link itself is
			// opened. Nothing of whoever was here before is left there.
			if ( !Shell.main && ( found.invite || found.owner ) ) {
				field.value = "";
				return location.assign( this.addressOf( found ) );
			}
			Screen.busy( event.submitter ?? event.target.querySelector( "button" ) , async () => {
				// A key with a mistake in it stays, so that only the mistake is typed again.
				if ( found.recovery !== undefined ) return this.useRecovery( found.recovery );
				const before = Transport.expected();
				try {
					await this.look( found );
				} catch ( error ) {
					// Every other way in is still for the host from before.
					if ( error.code === "other_host" ) Transport.expect( before );
					throw error;
				}
				field.value = "";
			});
		});
		document.getElementById( "sign-in-button" ).addEventListener( "click" , ( event ) => Screen.busy( event.target , () => this.use() ) );
		const passkey = document.getElementById( "sign-in-passkey" );
		passkey.addEventListener( "click" , () => Screen.busy( passkey , () => this.usePasskey() ) );
		document.getElementById( "password-form" ).addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( event.target.querySelector( "button" ) , () => this.usePassword() );
		});
	},

	// share remembers whether this is a computer that others use too.
	share( isShared ) {
		Device.wantsShared = isShared;
		for ( const box of document.querySelectorAll( ".shell-shared input" ) ) box.checked = isShared;
	},

	// addressOf gives the address here that opens a link that was pasted.
	addressOf( { secret , invite , host , owner , key } ) {
		const all = { link: secret , invite , host , owner , key , shared: Device.wantsShared ? "1" : null };
		const parts = new URLSearchParams( Object.entries( all ).filter( ( [ , value ] ) => value ) );
		return `/_host/${invite ? "join" : "sign-in"}#${parts}`;
	},

	// showWays puts the ways to get in somewhere: on the screen of someone signed out,
	// or in My account if this browser cannot open docs. At an app's address, only a link
	// for the app gets in.
	showWays( place ) {
		document.getElementById( "sign-in-passkey" ).hidden = Shell.main !== "" || !Passkey.isPossible();
		document.getElementById( place ).append( document.getElementById( "ways" ) );
	},

	async showSignedOut() {
		this.showWays( "ways-signed-out" );
		// An older host, or one that is away, has no answer. Links still work then.
		const { passwords } = await Transport.send( "session.ways" ).catch( () => ( { passwords: false } ) );
		document.getElementById( "password-form" ).hidden = !passwords;
		document.getElementById( "signed-out-body" ).textContent = Text.get( passwords ? "signed_out.body_password" : "signed_out.body" );
		Screen.show( "signed-out" );
	},

	// fromAddress takes the link out of the address, so it stays neither there nor
	// in the history.
	fromAddress() {
		const found = this.read( location.hash );
		if ( new URLSearchParams( location.hash.slice( 1 ) ).has( "shared" ) ) this.share( true );
		if ( location.hash ) history.replaceState( null , "" , location.pathname );
		return found;
	},

	// write makes a link of the secret that the host gave. Where it leads and which host it
	// is for are not taken from there, because the link's own key goes along.
	// `owner` is what the owner is known by, for whoever has not been here before.
	write( origin , given , key , { owner , name = "link" } = {} ) {
		const found = this.read( given );
		const secret = found?.secret ?? found?.invite;
		if ( !secret ) throw new HostError( 0 , { code: "unreachable" , message: Text.get( "errors.unreachable" ) , source: "browser" } );
		const parts = new URLSearchParams( { [ name ]: secret , host: Crypt.fingerprint( Transport.hostKey() ) } );
		if ( owner ) parts.set( "owner" , owner );
		if ( key ) parts.set( "key" , key );
		return `${origin}/_host/${name === "invite" ? "join" : "sign-in"}#${parts}`;
	},

	// read finds what is in a whole link, in the part after #, or in a recovery key that
	// was typed, or gives null. Other names after # are ignored.
	read( text ) {
		const parts = new URLSearchParams( text.trim().replace( /^[^#]*#/ , "" ) );
		const [ secret , invite , host , owner , key ] = [ "link" , "invite" , "host" , "owner" , "key" ].map( ( name ) => parts.get( name ) );
		if ( invite && host && owner ) return { invite , host , owner , key };
		if ( secret && host ) return { secret , host , key , owner , origin: URL.canParse( text.trim() ) ? new URL( text.trim() ).origin : "" };
		const recovery = parts.get( "recovery" ) ?? text;
		return Recovery.isLike( recovery ) ? { recovery } : null;
	},

	// readShared gives a link for people with no account, if it is one of this address.
	readShared( text ) {
		if ( !URL.canParse( text.trim() ) ) return null;
		const address = new URL( text.trim() );
		return address.origin === location.origin && Visits.read( address ) ? address.href : null;
	},

	// open shows what an address asks for.
	open( found ) {
		if ( found.recovery === undefined ) return this.look( found );
		this.with = found;
		this.describe( Text.get( "sign_in.heading" ) , Text.get( "sign_in.body_recovery" ) );
	},

	describe( heading , body , change = "" , warning = "" ) {
		const texts = { "sign-in-heading": heading , "sign-in-body": body , "sign-in-switch": change , "sign-in-closed": warning };
		for ( const [ id , text ] of Object.entries( texts ) ) {
			const element = document.getElementById( id );
			element.textContent = text;
			element.hidden = !text;
		}
		Screen.show( "sign-in" );
	},

	async look( link ) {
		if ( link.invite ) return Shell.main ? this.bad( "join.bad_link" ) : Joining.look( link );
		Transport.expect( link.host );
		let found;
		try {
			found = await Transport.send( "links.look" , { link: link.secret } );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			return this.bad( "sign_in.bad_link" );
		}
		// It is for one app, and only good at its address. Its key goes there only if the
		// link itself names that address, and not just the host.
		if ( found.address ) {
			const key = link.origin === found.address ? link.key : null;
			const parts = Object.entries( { link: link.secret , host: link.host , key } ).filter( ( [ , value ] ) => value );
			return location.replace( `${found.address}/_host/sign-in#${new URLSearchParams( parts )}` );
		}
		this.with = link;
		const setup = found.kind === "setup";
		let heading = Text.get( setup ? "sign_in.heading_setup" : "sign_in.heading" );
		if ( found.name ) heading = Text.get( "sign_in.heading_named" , { name: found.name } );
		const opens = setup || ( found.opens_docs && link.key );
		const waits = found.signed_in_as ? await Waiting.count().catch( () => 0 ) : 0;
		this.describe(
			heading,
			Text.get( setup ? "sign_in.body_setup" : found.restores ? "sign_in.body_restores" : "sign_in.body" ),
			found.signed_in_as ? [ Text.get( "sign_in.switch" , { name: found.signed_in_as } ) , waits > 0 && Text.get( "sign_in.switch_waits" , { count: waits } ) ].filter( Boolean ).join( " " ) : "",
			opens ? "" : Text.get( "sign_in.closed" ),
		);
	},

	async use() {
		if ( this.with.recovery !== undefined ) return this.useRecovery( this.with.recovery );
		const { secret , key , owner } = this.with;
		const device = await Device.make();
		let used;
		try {
			used = await Second.send( "links.use" , { link: secret , device } );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			return this.bad( "sign_in.bad_link" );
		}
		if ( !used ) return;
		if ( used.app ) return this.useAppLink( used , secret.split( "." )[ 1 ] , key );
		await Device.keep( Transport.hostKey() );
		if ( !key || !used.owner_key ) return this.go( used.next );
		if ( used.restores || owner ) {
			await Owner.enterWithRestore( secret.split( "." )[ 1 ] , { key , owner } , used );
			this.with = null;
			return Joining.showRecovery();
		}
		await this.enter( used.next , () => Owner.enterWithLink( secret.split( "." )[ 1 ] , key , used.owner_key ) );
	},

	// useAppLink goes on after a link for one app, which brings the keys for it. Without good ones
	// the app opens as far as it can.
	async useAppLink( used , id , key , more = {} ) {
		const saved = await Device.read( "next" );
		const main = await Transport.main();
		let keys = null;
		try {
			if ( key && used.app_keys ) keys = this.openAppKeys( used , id , key );
		} catch ( error ) {
			console.error( error );
		}
		await Device.keepAt( saved , { host: Transport.hostKey() , main , app: used.app , by: "link" , ...more } , keys?.list?.person );
		await this.enter( used.next , async () => {
			await Transport.restart();
			if ( keys ) await AppKeys.save( used , keys );
		});
	},

	openAppKeys( { app , app_keys } , id , key ) {
		const opened = Crypt.open( Crypt.fromBase64( key ) , "app.link" , [ id , app ] , Crypt.fromBase64( app_keys ) );
		return JSON.parse( new TextDecoder().decode( opened ) );
	},

	async usePasskey() {
		const found = await Passkey.ask();
		// One that opens docs is on the person's list. Any other can still be one that signs in.
		const holder = found.secret && await Owner.holder( "passkey" , "" , found.secret );
		if ( holder && await this.useHolder( holder ) ) return;
		await this.useSimple( found );
	},

	// useSimple signs in with a passkey that the host checks by itself. It opens no docs.
	async useSimple( { said , handshake } ) {
		const device = await Device.make();
		let used;
		try {
			used = await Transport.send( "passkeys.sign_in" , { ...said , device } );
		} catch ( error ) {
			if ( error.code !== "not_found" ) throw error;
			if ( await Transport.handshake() !== handshake ) throw Passkey.late();
			await this.showIfNeeded();
			return Screen.problem( Text.get( "sign_in.unknown_holder" ) );
		}
		await this.keepTaken();
		await this.go( used.next );
	},

	async usePassword() {
		const [ name , password ] = [ "password-name" , "password-value" ].map( ( id ) => document.getElementById( id ) );
		const device = await Device.make();
		const used = await Second.send( "passwords.sign_in" , { name: name.value , password: password.value , device } );
		password.value = "";
		if ( !used ) return;
		await this.keepTaken();
		await this.go( used.next );
	},

	// keepTaken is for what signs in without proving the host.
	async keepTaken() {
		const isProved = await this.isProved();
		await Device.keep( Transport.hostKey() , true , !isProved );
	},

	// isProved says whether a link or a list has said which host this is.
	async isProved() {
		return Transport.isProved() && !( await Device.read() )?.taken;
	},

	async useRecovery( typed ) {
		const secret = Recovery.read( typed );
		if ( !secret ) {
			await this.showIfNeeded();
			return Screen.problem( Text.get( "sign_in.recovery_mistake" ) );
		}
		if ( await this.useHolder( await Owner.holder( "recovery" , "" , secret ) ) ) return;
		await this.showIfNeeded();
		Screen.problem( Text.get( "sign_in.unknown_holder" ) );
	},

	// showIfNeeded goes back to the screen where another way can be tried.
	async showIfNeeded() {
		if ( !document.getElementById( "screen-sign-in" ).hidden ) await this.showSignedOut();
	},

	// useHolder signs in with a signature over the connection. If the connection was
	// replaced in between, the signature is for the old one and is made again. It gives false if the
	// host does not know the holder.
	async useHolder( holder ) {
		const device = await Device.make();
		let used;
		while ( !used ) {
			const handshake = await Transport.handshake();
			const fields = [ handshake , Crypt.fromBase64( device.box ) , Crypt.fromBase64( device.sign ) ];
			const signature = Crypt.base64( await Crypt.sign( holder.key , "holder.sign-in" , fields ) );
			try {
				used = await Transport.send( "holders.sign_in" , { holder: holder.id , signature , device } );
			} catch ( error ) {
				if ( error.code !== "not_found" ) throw error;
				if ( await Transport.handshake() !== handshake ) continue;
				return false;
			}
		}
		const isProved = await this.isProved();
		await Device.keep( Transport.hostKey() , isProved );
		await this.enter( used.next , () => Owner.enterWithHolder( holder , isProved ) );
		return true;
	},

	// enter opens the owner's docs in this browser, which is signed in by now. If only
	// that fails, the next screen says how to go on.
	async enter( next , work ) {
		try {
			await work();
		} catch ( error ) {
			if ( !await Device.read() ) {
				await this.showSignedOut();
				throw error;
			}
			console.error( error );
		}
		await this.go( next );
	},

	async go( next ) {
		this.with = null;
		// An app's address is waiting for a pass, which only this opening knows of.
		if ( Pass.asked ) {
			await Transport.restart();
			return Shell.open();
		}
		// Whoever pasted a link at an address gets that address.
		const asked = location.pathname;
		if ( next === "/" && ![ "/_host/sign-in" , "/_host/join" ].includes( asked ) ) next = asked;
		// What waits for a yes there is after the #, and with that alone nothing would load again.
		if ( asked === AllowClient.PATH && location.hash ) return location.reload();
		location.replace( next );
	},

	async bad( text ) {
		// Nothing was asked of the host at this address before, if a link opened it.
		Shell.setMain( await Transport.main() );
		if ( Shell.main ) Pass.show( "signed_out" ); else await this.showSignedOut();
		Screen.problem( Text.get( text ) );
	},
};
