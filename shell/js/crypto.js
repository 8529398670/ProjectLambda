// The only file in the browser that uses sodium or WebCrypto. Everything the shell
// seals, opens, signs or checks goes through it, in the same bytes as the host's
// src/encryption/.

class CannotOpen extends Error {}

const Crypt = {
	// What is sealed or signed, by its label: the types of the fields it is tied to.
	// A label never stands for two kinds of things, so one never passes as another.
	sealed: {
		"doc.body": [ "uuid" , "number" ],
		"doc.undo": [ "uuid" , "number" , "uuid" ],
		"doc.key": [ "uuid" ],
		"doc.files": [ "uuid" ],
		"file.key": [ "uuid" , "uuid" ],
		"file.info": [ "uuid" ],
		"file.piece": [ "uuid" , "number" ],
		"record": [ "text" , "zero" , "bytes" ],
		"owner.key": [ "number" , "uuid" ],
		"owner.link": [ "uuid" ],
		"owner.anchor": [ "uuid" ],
		"person.key": [ "uuid" , "number" , "uuid" ],
		"person.recovery": [ "uuid" , "number" , "number" ],
		"person.link": [ "uuid" , "uuid" ],
		"invite.key": [ "uuid" ],
		"app.pass": [ "uuid" , "text" ],
		"app.link": [ "uuid" , "uuid" ],
		"app.keys": [ "uuid" , "uuid" ],
		"account.key": [ "uuid" , "number" ],
		"doc.key.account": [ "uuid" , "uuid" , "number" ],
		"doc.key.list": [ "uuid" , "uuid" , "uuid" , "number" ],
		"list.key": [ "uuid" , "number" , "uuid" ],
		"list.older": [ "uuid" , "number" ],
		"link.keys": [ "uuid" , "number" , "number" ],
		"box.key": [ "uuid" , "uuid" ],
		"box.entry": [ "uuid" , "uuid" ],
		"channel.message": [ "uuid" , "uuid" , "number" ],
		"wire.to-host": [ "uuid" , "number" ],
		"wire.to-shell": [ "uuid" , "number" ],
		"wire.beside": [ "uuid" , "number" ],
		"wire.event": [ "uuid" , "number" , "number" ],
		"job.result": [ "uuid" , "uuid" , "number" ],
		"escrow.keys": [ "uuid" , "uuid" , "number" ],
		"key.subkeys": [ "uuid" , "uuid" , "number" , "uuid" ],
		"client.key": [ "text" ],
		"mirror.state": [ "uuid" , "uuid" ],
		"carry.copy": [ "uuid" , "number" , "uuid" ],
		"mirror.said": [ "uuid" , "uuid" , "number" , "uuid" ],
		"merge.key": [ "uuid" , "uuid" , "number" ],
	},
	signed: {
		"owner.list": [ "text" ],
		"owner.recovery": [ "text" ],
		"person.list": [ "text" ],
		"person.restore": [ "uuid" , "uuid" , "hash" , "number" ],
		"person.voucher": [ "uuid" , "hash" ],
		"person.public": [ "text" ],
		"person.known": [ "uuid" , "hash" ],
		"account.public": [ "text" ],
		"account.right": [ "text" ],
		"account.rights": [ "text" ],
		"lambda.permit": [ "text" ],
		// The shell never makes this one. Nothing else may have the same name.
		"backup.tested": [ "text" ],
		"doc.change": [ "uuid" , "uuid" , "uuid" , "uuid" , "number" , "flag" , "uuid" , "number" , "sized" , "sized" , "sized" , "text" ],
		"doc.undo": [ "uuid" , "uuid" , "uuid" , "uuid" , "number" , "uuid" , "number" , "hash" ],
		"doc.shared": [ "uuid" , "uuid" , "uuid" , "uuid" , "uuid" , "number" , "number" , "number" , "flag" , "uuid" , "number" , "sized" , "sized" , "sized" , "text" ],
		"doc.shared-undo": [ "uuid" , "uuid" , "uuid" , "uuid" , "number" , "uuid" , "number" , "hash" , "uuid" , "number" ],
		"list.text": [ "text" ],
		"encryption.pick": [ "text" ],
		"link.text": [ "text" ],
		"merged.into": [ "text" ],
		"merge.yes": [ "uuid" , "hash" ],
		"carry.part": [ "uuid" , "number" , "uuid" , "hash" ],
		"copy.offer": [ "uuid" , "uuid" , "uuid" , "text" ],
		"mirror.agree": [ "uuid" , "uuid" , "uuid" , "text" ],
		"mirror.change": [ "uuid" , "uuid" , "number" , "uuid" , "hash" ],
		"collection.mode": [ "uuid" , "uuid" , "number" , "byte" ],
		"connection.open": [ "hash" ],
		"holder.sign-in": [ "hash" , "boxKey" , "signKey" ],
	},

	// What only someone with the same key can make.
	proved: {
		"invite.proof": [ "uuid" , "uuid" , "hash" ],
	},

	// Every sealed or signed value starts with one byte that names its algorithm.
	XCHACHA: 0x01,
	HYBRID: 0x02,
	ED25519: 0x81,
	NONCE: 24,
	TAG: 16,
	CARRIER: 1120,

	// Why nothing can be sealed or opened: "old_browser", "broken", or "" once every
	// check at the start was right.
	trouble: "broken",
	checkKeys: new Map(),

	// start gets the library ready and tries one known answer of each kind. If one is
	// wrong, everything here stays closed.
	async start() {
		this.trouble = "broken";
		try {
			if ( typeof JSON.rawJSON !== "function" || !await this.hasEd25519() ) {
				this.trouble = "old_browser";
				return;
			}
			await sodium.ready;
			if ( await this.isRight( KNOWN_ANSWERS ) ) this.trouble = "";
		} catch ( error ) {
			console.error( error );
		}
	},

	async hasEd25519() {
		try {
			await crypto.subtle.generateKey( "Ed25519" , false , [ "sign" , "verify" ] );
			return true;
		} catch {
			return false;
		}
	},

	// isRight tries one known answer for each thing that this file does.
	async isRight( { subkey , sealed , box , signature } ) {
		const same = ( bytes , text ) => sodium.to_hex( bytes ) === text;
		const hex = sodium.from_hex;
		if ( !same( this.derive( hex( subkey.parent ) , subkey.label , subkey.of ) , subkey.key ) ) return false;

		const value = this.utf8( sealed.value );
		const key = hex( sealed.key );
		if ( !same( this.sealWith( hex( sealed.nonce ) , key , sealed.label , sealed.fields , value ) , sealed.sealed ) ) return false;
		if ( !same( this.openWith( key , sealed.label , sealed.fields , hex( sealed.sealed ) ) , sodium.to_hex( value ) ) ) return false;
		if ( this.opens( () => this.openWith( key , sealed.label , sealed.fields , this.changed( hex( sealed.sealed ) ) ) ) ) return false;

		const pair = this.pairFrom( hex( box.secret ) );
		if ( !same( this.fingerprintOf( pair.publicKey ) , box.fingerprint ) ) return false;
		const made = this.sealBoxWith( hex( box.randomness ) , hex( box.nonce ) , pair.publicKey , box.label , box.fields , this.utf8( box.value ) );
		if ( !same( this.hash( null , made ) , box.hash ) ) return false;
		if ( !same( this.openBoxWith( pair , box.label , box.fields , made ) , sodium.to_hex( this.utf8( box.value ) ) ) ) return false;
		if ( this.opens( () => this.openBoxWith( pair , box.label , box.fields , this.changed( made ) ) ) ) return false;

		// Safari's signatures differ each time, so a new one is only ever checked.
		const signer = await this.signerFrom( hex( signature.secret ) );
		if ( !same( signer.publicKey , signature.public ) ) return false;
		const bytes = this.signedBytes( signature.label , signature.fields );
		const fresh = await this.signBytes( signer.key , bytes );
		return await this.checkBytes( signer.publicKey , bytes , hex( signature.signature ) )
			&& await this.checkBytes( signer.publicKey , bytes , fresh )
			&& !await this.checkBytes( signer.publicKey , bytes , this.changed( hex( signature.signature ) ) );
	},

	opens( work ) {
		try { work(); return true; } catch { return false; }
	},

	// changed gives the same bytes with one bit of the last one turned.
	changed( bytes ) {
		const other = bytes.slice();
		other[ other.length - 1 ] ^= 1;
		return other;
	},

	needsToWork() {
		if ( this.trouble ) throw new Error( `nothing can be sealed or opened: ${this.trouble}` );
	},

	// Bytes.

	utf8( text ) {
		// Half a character would silently become another one.
		if ( !text.isWellFormed() ) throw new TypeError( "the text has half a character" );
		return new TextEncoder().encode( text );
	},

	join( ...parts ) {
		const whole = new Uint8Array( parts.reduce( ( size , part ) => size + part.length , 0 ) );
		let at = 0;
		for ( const part of parts ) {
			whole.set( part , at );
			at += part.length;
		}
		return whole;
	},

	random( size ) {
		return crypto.getRandomValues( new Uint8Array( size ) );
	},

	// wipe overwrites secrets that are not needed any more. The browser may still
	// have copies of its own, which no script can reach.
	wipe( ...secrets ) {
		for ( const secret of secrets ) secret.fill( 0 );
	},

	// write gives the bytes of one field.
	write( type , value ) {
		const sizes = { hash: 32 , boxKey: 1216 , signKey: 32 };
		switch ( type ) {
			case "zero": return new Uint8Array( 1 );
			case "text": return this.utf8( value );
			case "bytes": return this.bytes( value );
			case "uuid": return this.uuid( value );
			case "number": return this.number( value );
			case "sized": return this.join( this.number( value.length ) , this.bytes( value ) );
			case "flag":
				if ( typeof value !== "boolean" ) throw new TypeError( "not true or false" );
				return Uint8Array.of( value ? 1 : 0 );
			case "byte":
				if ( !Number.isInteger( value ) || value < 0 || value > 255 ) throw new TypeError( "not a byte" );
				return Uint8Array.of( value );
			default:
				return this.bytes( value , sizes[ type ] );
		}
	},

	bytes( value , size = value.length ) {
		if ( !( value instanceof Uint8Array ) || value.length !== size ) throw new TypeError( `not ${size} bytes` );
		return value;
	},

	uuid( text ) {
		if ( !/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test( text ) ) throw new TypeError( "not a UUID" );
		return sodium.from_hex( text.replaceAll( "-" , "" ) );
	},

	number( value ) {
		if ( !Number.isSafeInteger( value ) || value < 0 ) throw new TypeError( "not a whole number" );
		const bytes = new Uint8Array( 8 );
		new DataView( bytes.buffer ).setBigUint64( 0 , BigInt( value ) );
		return bytes;
	},

	// place gives label, 0x00, the algorithm and the fields: what a sealed value is
	// tied to, and how what is signed starts.
	place( kinds , algorithm , label , values ) {
		if ( !Object.hasOwn( kinds , label ) ) throw new TypeError( `no such label: ${label}` );
		const types = kinds[ label ];
		const wanted = types.filter( ( type ) => type !== "zero" ).length;
		if ( values.length !== wanted ) throw new TypeError( `${label} needs ${wanted} fields` );
		const rest = values.slice();
		const fields = types.map( ( type ) => this.write( type , type === "zero" ? null : rest.shift() ) );
		return this.join( this.utf8( label ) , Uint8Array.of( 0 , algorithm ) , ...fields );
	},

	// Keys.

	// hash is BLAKE2b-256, keyed if there is a key.
	hash( key , ...parts ) {
		return sodium.crypto_generichash( 32 , this.join( ...parts ) , key );
	},

	// derive gives a subkey, by the rule in step 1 of the plan.
	derive( parent , label , of = null ) {
		const parts = of === null ? [] : [ new Uint8Array( 1 ) , this.uuid( of ) ];
		return this.hash( this.bytes( parent , 32 ) , this.utf8( label ) , ...parts );
	},

	subkey( parent , label , of = null ) {
		this.needsToWork();
		return this.derive( parent , label , of );
	},

	// proof gives 32 bytes that show that someone has the key, and what they say with it.
	proof( key , label , values ) {
		this.needsToWork();
		const types = this.proved[ label ];
		if ( values.length !== types.length ) throw new TypeError( `${label} needs ${types.length} fields` );
		return this.hash( this.bytes( key , 32 ) , this.utf8( label ) , new Uint8Array( 1 ) , ...types.map( ( type , at ) => this.write( type , values[ at ] ) ) );
	},

	fingerprintOf( publicKey ) {
		return this.hash( null , this.utf8( "fingerprint" ) , new Uint8Array( 1 ) , publicKey ).slice( 0 , 16 );
	},

	// fingerprint is the short name of a public key, as text.
	fingerprint( publicKey ) {
		this.needsToWork();
		return sodium.to_base64( this.fingerprintOf( publicKey ) , sodium.base64_variants.URLSAFE_NO_PADDING );
	},

	// code is what two people compare, or one person in two places. It is the start of such a name, in
	// letters and digits that nobody takes for each other.
	code( name ) {
		const letters = "ABCDEFGHJKMNPQRSTVWXYZ0123456789";
		const text = [ ...this.fromBase64( name ).subarray( 0 , 8 ) ].map( ( byte ) => letters[ byte % 32 ] ).join( "" );
		return `${text.slice( 0 , 4 )}-${text.slice( 4 )}`;
	},

	// Sealing with a key.

	seal( key , label , fields , value ) {
		this.needsToWork();
		return this.sealWith( this.random( this.NONCE ) , key , label , fields , value );
	},

	// open throws CannotOpen when anything is not as it was sealed.
	open( key , label , fields , sealed ) {
		this.needsToWork();
		return this.openWith( key , label , fields , sealed );
	},

	// Only the known answers choose a nonce.
	sealWith( nonce , key , label , fields , value ) {
		const place = this.place( this.sealed , this.XCHACHA , label , fields );
		return this.join( Uint8Array.of( this.XCHACHA ) , nonce , this.encrypt( value , place , nonce , key ) );
	},

	openWith( key , label , fields , sealed ) {
		const place = this.place( this.sealed , this.XCHACHA , label , fields );
		if ( sealed[ 0 ] !== this.XCHACHA || sealed.length < 1 + this.NONCE + this.TAG ) throw new CannotOpen();
		return this.decrypt( sealed.subarray( 1 + this.NONCE ) , place , sealed.subarray( 1 , 1 + this.NONCE ) , key );
	},

	encrypt( value , place , nonce , key ) {
		return sodium.crypto_aead_xchacha20poly1305_ietf_encrypt( this.bytes( value ) , place , null , nonce , this.bytes( key , 32 ) );
	},

	decrypt( sealed , place , nonce , key ) {
		this.bytes( key , 32 );
		try {
			return sodium.crypto_aead_xchacha20poly1305_ietf_decrypt( null , sealed , place , nonce , key );
		} catch {
			throw new CannotOpen();
		}
	},

	// Sealing to a public key, with X-Wing.

	// boxPair makes the pair that follows from a secret.
	boxPair( secret ) {
		this.needsToWork();
		return this.pairFrom( secret );
	},

	pairFrom( secret ) {
		const { publicKey , privateKey } = sodium.crypto_kem_xwing_seed_keypair( this.bytes( secret , 32 ) );
		return { publicKey , privateKey };
	},

	// share makes a secret to share with the holder of a private key, and what carries
	// it there.
	share( publicKey ) {
		this.needsToWork();
		return this.shareFrom( this.random( 64 ) , publicKey );
	},

	shareFrom( randomness , publicKey ) {
		const { ciphertext , sharedSecret } = sodium.crypto_kem_xwing_enc_deterministic( this.bytes( publicKey , 1216 ) , randomness );
		return { carrier: ciphertext , secret: sharedSecret };
	},

	receive( pair , carrier ) {
		this.needsToWork();
		return this.receiveWith( pair , carrier );
	},

	receiveWith( pair , carrier ) {
		try {
			return sodium.crypto_kem_xwing_dec( this.bytes( carrier , this.CARRIER ) , pair.privateKey );
		} catch {
			throw new CannotOpen();
		}
	},

	sealBox( publicKey , label , fields , value ) {
		this.needsToWork();
		return this.sealBoxWith( this.random( 64 ) , this.random( this.NONCE ) , publicKey , label , fields , value );
	},

	openBox( pair , label , fields , sealed ) {
		this.needsToWork();
		return this.openBoxWith( pair , label , fields , sealed );
	},

	sealBoxWith( randomness , nonce , publicKey , label , fields , value ) {
		const place = this.place( this.sealed , this.HYBRID , label , fields );
		const { carrier , secret } = this.shareFrom( randomness , publicKey );
		const key = this.boxKey( secret , carrier , publicKey );
		const sealed = this.encrypt( value , place , nonce , key );
		this.wipe( secret , key );
		return this.join( Uint8Array.of( this.HYBRID ) , carrier , nonce , sealed );
	},

	openBoxWith( pair , label , fields , sealed ) {
		const place = this.place( this.sealed , this.HYBRID , label , fields );
		const start = 1 + this.CARRIER;
		if ( sealed[ 0 ] !== this.HYBRID || sealed.length < start + this.NONCE + this.TAG ) throw new CannotOpen();
		const carrier = sealed.slice( 1 , start );
		const secret = this.receiveWith( pair , carrier );
		const key = this.boxKey( secret , carrier , pair.publicKey );
		try {
			return this.decrypt( sealed.subarray( start + this.NONCE ) , place , sealed.subarray( start , start + this.NONCE ) , key );
		} finally {
			this.wipe( secret , key );
		}
	},

	boxKey( secret , carrier , publicKey ) {
		return this.hash( secret , this.utf8( "box" ) , new Uint8Array( 1 ) , carrier , publicKey );
	},

	// The sealed connection.

	// connectionKeys gives what both ends of a connection know once it is open: a key
	// for each direction, and the hash that stands for everything sent to open it.
	connectionKeys( hostKey , sent , answered , first , second ) {
		this.needsToWork();
		const zero = new Uint8Array( 1 );
		const hash = this.hash( null , this.utf8( "connection" ) , zero , this.bytes( hostKey , 1216 ) , sent , answered );
		const key = ( label ) => this.hash( this.bytes( first , 32 ) , this.utf8( label ) , zero , this.bytes( second , 32 ) , hash );
		return { hash , toHost: key( "wire.to-host" ) , toShell: key( "wire.to-shell" ) };
	},

	// The keys of this device.

	// newDevice makes them. The secret is sealed by a key that no script can read, and
	// the signing key is one that no script can read either. The browser can save both
	// as they are. `lock` is that key if the browser has one already, and what it locked
	// still opens then.
	async newDevice( lock ) {
		this.needsToWork();
		const secret = this.random( 32 );
		try {
			lock ??= await crypto.subtle.generateKey( { name: "AES-GCM" , length: 256 } , false , [ "encrypt" , "decrypt" ] );
			const nonce = this.random( 12 );
			const sealed = new Uint8Array( await crypto.subtle.encrypt( { name: "AES-GCM" , iv: nonce } , lock , secret ) );
			const { publicKey , privateKey } = await crypto.subtle.generateKey( "Ed25519" , false , [ "sign" , "verify" ] );
			const sign = new Uint8Array( await crypto.subtle.exportKey( "raw" , publicKey ) );
			return {
				box: this.pairFrom( secret ).publicKey,
				sign,
				saved: { signer: privateKey , lock , nonce , sealed , sign },
			};
		} finally {
			this.wipe( secret );
		}
	},

	// relock gives the same saved keys, sealed by another key of this browser.
	async relock( { lock , nonce , sealed , ...saved } , next ) {
		this.needsToWork();
		const secret = new Uint8Array( await crypto.subtle.decrypt( { name: "AES-GCM" , iv: nonce } , lock , sealed ) );
		try {
			const again = this.random( 12 );
			return { ...saved , lock: next , nonce: again , sealed: new Uint8Array( await crypto.subtle.encrypt( { name: "AES-GCM" , iv: again } , next , secret ) ) };
		} finally {
			this.wipe( secret );
		}
	},

	// deviceBox gives the pair of the saved keys, for as long as something is opened
	// with it.
	async deviceBox( { lock , nonce , sealed } ) {
		this.needsToWork();
		const secret = new Uint8Array( await crypto.subtle.decrypt( { name: "AES-GCM" , iv: nonce } , lock , sealed ) );
		try { return this.pairFrom( secret ); } finally { this.wipe( secret ); }
	},

	// appKeysLock gives what the saved device seals its keys for an app with.
	async appKeysLock( { lock , nonce , sealed } ) {
		this.needsToWork();
		const secret = new Uint8Array( await crypto.subtle.decrypt( { name: "AES-GCM" , iv: nonce } , lock , sealed ) );
		try { return this.subkey( secret , "device.app-keys" ); } finally { this.wipe( secret ); }
	},

	// lockOf gives a key for sealHere that follows from another one.
	async lockOf( bytes ) {
		this.needsToWork();
		return crypto.subtle.importKey( "raw" , bytes , "AES-GCM" , false , [ "encrypt" , "decrypt" ] );
	},

	// sealHere seals something that only this browser keeps, tied to its place.
	async sealHere( lock , place , value ) {
		this.needsToWork();
		const nonce = this.random( 12 );
		const sealed = await crypto.subtle.encrypt( { name: "AES-GCM" , iv: nonce , additionalData: this.utf8( place ) } , lock , value );
		return this.join( nonce , new Uint8Array( sealed ) );
	},

	async openHere( lock , place , sealed ) {
		this.needsToWork();
		const options = { name: "AES-GCM" , iv: sealed.subarray( 0 , 12 ) , additionalData: this.utf8( place ) };
		return new Uint8Array( await crypto.subtle.decrypt( options , lock , sealed.subarray( 12 ) ) );
	},

	// base64 writes bytes for a request, as the host reads them.
	base64( bytes ) {
		return sodium.to_base64( bytes , sodium.base64_variants.URLSAFE_NO_PADDING );
	},

	// fromBase64 throws if it is not exactly what base64 writes.
	fromBase64( text ) {
		return sodium.from_base64( text , sodium.base64_variants.URLSAFE_NO_PADDING );
	},

	// hashText stands for exactly this text.
	hashText( text ) {
		this.needsToWork();
		return this.base64( this.hash( null , this.utf8( text ) ) );
	},

	// shortHash stands for exactly this text too, as a UUID.
	shortHash( text ) {
		this.needsToWork();
		return this.uuidText( this.hash( null , this.utf8( text ) ).slice( 0 , 16 ) );
	},

	// madeDoc gives the UUID of a doc that a lambda makes. It follows from the action, so no
	// doc from before can have it.
	madeDoc( action , collection , id ) {
		this.needsToWork();
		const parts = [ this.utf8( "doc.made" ) , new Uint8Array( 1 ) , this.uuid( action ) , this.uuid( collection ) , this.utf8( id ) ];
		return this.uuidText( this.hash( null , ...parts ).slice( 0 , 16 ) );
	},

	// listFor gives the UUID of a list that follows from what it is for. So there is one of a kind,
	// and whoever needs it knows where it is.
	listFor( what , ids , more = "" ) {
		this.needsToWork();
		const parts = [ this.utf8( what ) , new Uint8Array( 1 ) , ...ids.map( ( id ) => this.uuid( id ) ) , this.utf8( more ) ];
		return this.uuidText( this.hash( null , ...parts ).slice( 0 , 16 ) );
	},

	// fileId gives the UUID of a file. It follows from the file's key, so nobody can pass off
	// a file as another one.
	fileId( key ) {
		return this.uuidText( this.subkey( key , "file.id" ).slice( 0 , 16 ) );
	},

	// hashBytes stands for exactly these bytes.
	hashBytes( bytes ) {
		this.needsToWork();
		return this.base64( this.hash( null , bytes ) );
	},

	// uuidText is the other way round from uuid.
	uuidText( bytes ) {
		return sodium.to_hex( this.bytes( bytes , 16 ) ).replace( /^(.{8})(.{4})(.{4})(.{4})/ , "$1-$2-$3-$4-" );
	},

	// Signing. WebCrypto does it, because it is much faster than the library.

	// signer makes the signing pair that follows from a secret. No script can read the
	// private half out of it again.
	async signer( secret ) {
		this.needsToWork();
		return this.signerFrom( secret );
	},

	async signerFrom( secret ) {
		// WebCrypto takes a private key only in this wrapping, which is always the same.
		const wrapped = this.join( sodium.from_hex( "302e020100300506032b657004220420" ) , this.bytes( secret , 32 ) );
		const { publicKey , privateKey } = sodium.crypto_sign_seed_keypair( secret );
		try {
			return { publicKey , key: await crypto.subtle.importKey( "pkcs8" , wrapped , "Ed25519" , false , [ "sign" ] ) };
		} finally {
			this.wipe( wrapped , privateKey );
		}
	},

	// sign takes the key of a signer, or one that WebCrypto made for this device.
	async sign( key , label , fields ) {
		this.needsToWork();
		return this.signBytes( key , this.signedBytes( label , fields ) );
	},

	// check says whether the holder of a public key signed exactly this.
	async check( publicKey , label , fields , signature ) {
		this.needsToWork();
		return this.checkBytes( publicKey , this.signedBytes( label , fields ) , signature );
	},

	signedBytes( label , fields ) {
		return this.place( this.signed , this.ED25519 , label , fields );
	},

	async signBytes( key , bytes ) {
		return this.join( Uint8Array.of( this.ED25519 ) , new Uint8Array( await crypto.subtle.sign( "Ed25519" , key , bytes ) ) );
	},

	async checkBytes( publicKey , bytes , signature ) {
		this.bytes( publicKey , 32 );
		if ( signature[ 0 ] !== this.ED25519 || signature.length !== 65 ) return false;
		// Many docs are signed with the same few keys.
		const name = sodium.to_hex( publicKey );
		if ( !this.checkKeys.has( name ) ) {
			if ( this.checkKeys.size >= 100 ) this.checkKeys.clear();
			this.checkKeys.set( name , crypto.subtle.importKey( "raw" , publicKey , "Ed25519" , false , [ "verify" ] ) );
		}
		try {
			return await crypto.subtle.verify( "Ed25519" , await this.checkKeys.get( name ) , signature.subarray( 1 ) , bytes );
		} catch {
			return false;
		}
	},
};
