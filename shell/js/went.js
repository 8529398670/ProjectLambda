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
			const { kind: of , from , to , number , previous , ...rest } = JSON.parse( text );
			const chain = chains.get( from ) ?? [];
			const before = chain.at( -1 );
			const isNext = before ? previous === before.hash && number === before.number + 1 : previous === null && number === 1 && from !== to;
			if ( of !== kind || !ListText.isId( from ) || !ListText.isId( to ) || !isNext || Object.keys( rest ).length > 0 ) throw new CannotOpen();
			chain.push( { from , to , number , text , signatures , hash: Crypt.hashText( text ) } );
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
