// What everybody else knows of the owner's key: a chain of short texts, where each key signs the
// next one. An invite names the text that was the newest then. The key in it is what people seal
// their own secret to, so that the owner can bring them back if they lose every way in.
const OwnerKey = {
	pair( secret ) {
		return Crypt.boxPair( Crypt.subkey( secret , "owner.recovery" ) );
	},

	// make writes the text about a key. The one before it signs it, if there is one.
	async make( secret , number , before = null ) {
		const { publicKey , key } = await Owner.signer( secret );
		const text = JSON.stringify( { number , previous: before?.hash ?? null , sign: Crypt.base64( publicKey ) , box: Crypt.base64( this.pair( secret ).publicKey ) } );
		const signer = before ? ( await Owner.signer( before.secret ) ).key : key;
		return { text , signature: Crypt.base64( await Crypt.sign( signer , "owner.recovery" , [ text ] ) ) };
	},

	// read takes nothing from the host but the text and its signature. Whatever else it sends
	// beside them does not count.
	read( { text , signature } ) {
		const { number , previous , sign , box } = JSON.parse( text );
		return { number , previous , sign , box , text , signature , hash: Crypt.hashText( text ) };
	},

	// follow gives the newest text, from one whose hash is known. An owner who had to start over
	// has a key that nobody can follow to.
	async follow( texts , hash ) {
		const all = texts.map( ( one ) => this.read( one ) );
		const from = all.findIndex( ( one ) => one.hash === hash );
		if ( from === -1 ) throw Owner.wrong();
		for ( let at = from + 1; at < all.length; at++ ) {
			const [ before , one ] = [ all[ at - 1 ] , all[ at ] ];
			const isRight = one.previous === before.hash && one.number > before.number;
			if ( !isRight || !await Crypt.check( Crypt.fromBase64( before.sign ) , "owner.recovery" , [ one.text ] , Crypt.fromBase64( one.signature ) ) ) throw Owner.wrong();
		}
		return all.at( -1 );
	},

	// newestOf gives the newest text as the host has it, without a check.
	newestOf( texts ) {
		const last = texts.at( -1 );
		return last ? this.read( last ) : null;
	},

	// fingerprint is what two people can compare over the phone. It is of both keys, because what
	// people seal goes to the second one.
	fingerprint( { sign , box } ) {
		return Crypt.fingerprint( Crypt.utf8( `${sign}.${box}` ) );
	},

	// ownFingerprint is made from the keys in this browser, and not from what the host says.
	ownFingerprint() {
		return this.fingerprint( { sign: Owner.version.list.sign , box: Crypt.base64( this.pair( Owner.secret ).publicKey ) } );
	},

	// own gives the text about the owner key that this browser has, or nothing.
	own( texts , { list } , secret ) {
		const own = Crypt.base64( this.pair( secret ).publicKey );
		return texts.map( ( one ) => this.read( one ) ).find( ( { number , sign , box } ) => number === list.key_number && sign === list.sign && box === own );
	},

	// wrap seals somebody's secret for the owner.
	wrap( owner , person , number , secret ) {
		const key = Crypt.sealBox( Crypt.fromBase64( owner.box ) , "person.recovery" , [ person , number , owner.number ] , secret );
		return { number , owner: owner.number , key: Crypt.base64( key ) };
	},

	unwrap( secret , person , { number , owner , key } ) {
		return Crypt.openBox( this.pair( secret ) , "person.recovery" , [ person , number , owner ] , Crypt.fromBase64( key ) );
	},

	// anew gives what goes along with a new owner key: the text about it, everybody's secret
	// sealed for it, and what the owner picked signed with it. So the owner can help everybody all
	// the time.
	async anew( { owner_texts , wraps , pick } , version , old , secret ) {
		const [ number , before ] = [ version.list.key_number + 1 , this.own( owner_texts , version , old ) ];
		const owner_text = await this.make( secret , number , before && { hash: before.hash , secret: old } );
		const owner = this.read( owner_text );
		const sealed = [];
		for ( const wrap of wraps.filter( ( one ) => one.owner === number - 1 ) ) {
			try {
				const inside = this.unwrap( old , wrap.person , wrap );
				sealed.push( { person: wrap.person , ...this.wrap( owner , wrap.person , wrap.number , inside ) } );
				Crypt.wipe( inside );
			} catch ( error ) {
				// Their own browser does it.
				console.error( error );
			}
		}
		return { owner_text , wraps: sealed , ...await Picks.again( pick , version.list , secret ) };
	},

	// keepUp does what is due when a browser that can open docs is opened. The owner says which
	// key is theirs now, and anybody else seals their secret for it.
	async keepUp( found ) {
		const { person , owner , key_number } = Owner.version.list;
		if ( !person ) {
			if ( !this.own( found.owner_texts , Owner.version , Owner.secret ) ) await Transport.send( "owner.publish" , await this.make( Owner.secret , key_number ) );
			return;
		}
		await PersonKey.keepUp( found , Owner.version.list , Owner.secret );
		let newest;
		try {
			newest = await this.follow( found.owner_texts , owner.hash );
		} catch ( error ) {
			// The owner started over, or somebody made one up. Until the person says which, nothing is
			// sealed for it.
			const strange = this.newestOf( found.owner_texts );
			if ( !strange ) throw error;
			Notices.askKey( strange );
			throw new HostError( 403 , { code: "key_changed" , message: Text.get( "errors.key_changed" ) , source: "browser" } );
		}
		if ( newest.hash !== owner.hash || !this.has( found.wrap , newest , key_number ) && await this.wants( found , newest ) ) await Owner.followOwner();
	},

	// has says whether the owner has somebody's newest secret, sealed for the newest key.
	has( wrap , owner , number ) {
		return wrap?.owner === owner.number && wrap.number === number;
	},

	// helps says whether the owner can bring this person back.
	async helps() {
		const found = await Owner.catchUp();
		return this.wants( found , await this.follow( found.owner_texts , Owner.version.list.owner.hash ) );
	},

	// wants says whether the owner wants to be able to bring this person back. One secret opens
	// everything that they have, so one instance that says no is enough.
	async wants( { pick , person , instances } , owner ) {
		const newest = await Picks.newest( pick , owner );
		return instances.every( ( id ) => Pick.counts( newest , id , person ).owner_recovery === "on" );
	},
};
