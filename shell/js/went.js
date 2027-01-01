// Where an account went when its docs were carried to another one, as signed texts. What was signed
// before that is checked in the old place, so this browser has to know that both accounts are of the
// same person. The owner key signs each text, and so does the account that it is about. The host
// passes them on and can make up none.
const Went = {
	// read gives the texts as chains, by the UUID that something had. It throws if one does not
	// follow from the one before.
	read( texts , kind ) {
		const chains = new Map();
		for ( const { text , signatures } of texts ) {
			const { kind: of , from , to , number , previous , keys , ...rest } = JSON.parse( text );
			const chain = chains.get( from ) ?? [];
			const before = chain.at( -1 );
			const isNext = before ? previous === before.hash && number === before.number + 1 : previous === null && number === 1 && from !== to;
			if ( of !== kind || !ListText.isId( from ) || !ListText.isId( to ) || !isNext || Object.keys( rest ).length > 0 || Boolean( keys ) !== ( kind === "person" ) ) throw new CannotOpen();
			chain.push( { from , to , number , keys , text , signatures , hash: Crypt.hashText( text ) } );
			chains.set( from , chain );
		}
		return chains;
	},

	// isSigned says whether the owner signed a text, and the account that went. `owners` has the
	// keys of the owner, and `known` those of accounts.
	async isSigned( went , owners , known ) {
		const byAccount = went.signatures.find( ( { account } ) => account === went.from );
		const sign = byAccount && known.get( went.from )?.keys.get( byAccount.key_number )?.sign;
		return await this.isByOwner( went , owners ) && this.isBy( sign , went.text , byAccount );
	},

	async isByOwner( { text , signatures } , owners ) {
		const byOwner = signatures.find( ( { account } ) => account === undefined );
		return this.isBy( byOwner && owners.find( ( { number } ) => number === byOwner.key_number )?.sign , text , byOwner );
	},

	async isBy( sign , text , by ) {
		return Boolean( sign ) && Crypt.check( Crypt.fromBase64( sign ) , "merged.into" , [ text ] , Crypt.fromBase64( by.signature ) );
	},

	// isOlder says whether the host left out a text that this browser has seen, or gives another one.
	async isOlder( from , chain ) {
		const seen = await Firsts.of( "went" , from );
		return Boolean( seen ) && chain[ seen.number - 1 ]?.hash !== seen.hash;
	},

	// heldBy gives who had an account one after the other, if its person was merged with another one: the
	// `texts` that say whose key signed each key of it, the number of the `last` one before whoever has it now,
	// and the `firsts`, the first key of each. The owner signed each time that it went to somebody, with the first keys of both, and
	// so did the account, with the newest key that it had then. So nobody can sign another one of that time
	// afterwards. There is nothing if it always had the same person.
	async heldBy( id , now , { before = [] , people = [] , owner_texts } , keys , root ) {
		const chains = [ ...this.read( before , "person" ).values() ];
		const by = ( one ) => one.signatures.find( ( { account } ) => account === id );
		const all = chains.flat().filter( by ).sort( ( a , b ) => by( a ).key_number - by( b ).key_number );
		if ( all.length === 0 ) return null;
		const owners = await Trust.ownerChain( owner_texts , root );
		for ( const chain of chains ) {
			if ( await this.isOlder( chain[ 0 ].from , chain ) ) throw new CannotOpen();
			for ( const one of chain ) if ( !await this.isByOwner( one , owners ) ) throw new CannotOpen();
		}
		const known = new Map();
		const textsOf = async ( person , first ) => {
			if ( !known.has( person ) ) known.set( person , await Trust.chain( people.find( ( one ) => one.person === person )?.texts ?? [] , person ) );
			if ( known.get( person )[ 0 ]?.hash !== first ) throw new CannotOpen();
			return known.get( person );
		};
		let [ holder , last , texts ] = [ all[ 0 ].from , 0 , [] ];
		for ( const one of all ) {
			const signed = by( one );
			// What comes back comes from where it was until then.
			const isBack = one.to === one.from;
			const left = isBack ? chains.find( ( [ { from } ] ) => from === one.from )[ one.number - 2 ] : one;
			if ( holder !== ( isBack ? left.to : one.from ) || signed.key_number <= last ) throw new CannotOpen();
			const own = await textsOf( holder , isBack ? left.keys.to : one.keys.from );
			texts = [ ...texts , ...own.filter( ( { number } ) => number > last && number <= signed.key_number ) ];
			const signers = await Trust.keysOf( id , keys , texts );
			if ( !await this.isBy( signers.get( signed.key_number )?.sign , one.text , signed ) ) throw new CannotOpen();
			( [ holder , last ] = [ one.to , signed.key_number ] );
		}
		if ( holder !== now ) throw new CannotOpen();
		const own = await textsOf( now , all.at( -1 ).keys.to );
		for ( const chain of chains ) await Firsts.keep( "went" , chain[ 0 ].from , { number: chain.at( -1 ).number , hash: chain.at( -1 ).hash } );
		return { texts: [ ...texts , ...own.filter( ( { number } ) => number > last ) ] , last , firsts: new Map( [ ...known ].map( ( [ person , [ { hash } ] ] ) => [ person , hash ] ) ) };
	},

	// standsFor gives the accounts that were merged into one: { account , takes_more , is_over }. The host
	// says which they are, and only those count that are the same one by what was signed.
	standsFor( { stands = [] } , same ) {
		return stands.filter( ( { account } ) => same.has( account ) );
	},

	// same gives every account that is the same one as `id`, now or before, with `id` itself.
	async same( me , id , { texts , owner_texts } , known ) {
		const [ chains , next , found ] = [ this.read( texts , "account" ) , [ id ] , new Set( [ id ] ) ];
		const owners = await Trust.ownerChain( owner_texts , await Trust.root( me ) );
		const links = [];
		for ( const [ from , chain ] of chains ) {
			if ( await this.isOlder( from , chain ) ) throw new CannotOpen();
			for ( const one of chain ) if ( !await this.isSigned( one , owners , known ) ) throw new CannotOpen();
			links.push( ...chain );
			const { number , hash } = chain.at( -1 );
			await Firsts.keep( "went" , from , { number , hash } );
		}
		while ( next.length > 0 ) {
			const at = next.pop();
			for ( const { from , to } of links ) {
				const other = from === at ? to : to === at ? from : null;
				if ( !other || found.has( other ) ) continue;
				found.add( other );
				next.push( other );
			}
		}
		return found;
	},
};
