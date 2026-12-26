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

	read( { text } ) {
		return { ...JSON.parse( text ) , hash: Crypt.hashText( text ) };
	},

	// follow gives the newest text, from one whose hash is known. An owner who had to start over
	// has a key that nobody can follow to.
	async follow( texts , hash ) {
		const all = texts.map( ( one ) => ( { ...this.read( one ) , ...one } ) );
		const from = all.findIndex( ( one ) => one.hash === hash );
		if ( from === -1 ) throw Owner.wrong();
		for ( let at = from + 1; at < all.length; at++ ) {
			const [ before , one ] = [ all[ at - 1 ] , all[ at ] ];
			const isRight = one.previous === before.hash && one.number > before.number;
			if ( !isRight || !await Crypt.check( Crypt.fromBase64( before.sign ) , "owner.recovery" , [ one.text ] , Crypt.fromBase64( one.signature ) ) ) throw Owner.wrong();
		}
		return all.at( -1 );
	},

	// own gives the text about the owner key that this browser has, or nothing.
	own( texts , { list } ) {
		return texts.map( ( one ) => this.read( one ) ).find( ( { number , sign } ) => number === list.key_number && sign === list.sign );
	},

	// wrap seals somebody's secret for the owner.
	wrap( owner , person , number , secret ) {
		const key = Crypt.sealBox( Crypt.fromBase64( owner.box ) , "person.recovery" , [ person , number , owner.number ] , secret );
		return { number , owner: owner.number , key: Crypt.base64( key ) };
	},

	unwrap( secret , person , { number , owner , key } ) {
		return Crypt.openBox( this.pair( secret ) , "person.recovery" , [ person , number , owner ] , Crypt.fromBase64( key ) );
	},

	// anew gives what goes along with a new owner key: the text about it, and everybody's secret
	// sealed for it. So the owner can help everybody all the time.
	async anew( { owner_texts , wraps } , version , old , secret ) {
		const [ number , before ] = [ version.list.key_number + 1 , this.own( owner_texts , version ) ];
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
		return { owner_text , wraps: sealed };
	},

	// keepUp does what is due when a browser that can open docs is opened. The owner says which
	// key is theirs now, and anybody else seals their secret for it.
	async keepUp( found ) {
		const { person , owner , key_number } = Owner.version.list;
		if ( !person ) {
			if ( !this.own( found.owner_texts , Owner.version ) ) await Transport.send( "owner.publish" , await this.make( Owner.secret , key_number ) );
			return;
		}
		const newest = await this.follow( found.owner_texts , owner.hash );
		if ( newest.hash !== owner.hash || found.wrap?.owner !== newest.number || found.wrap.number !== key_number ) await Owner.followOwner();
	},
};
