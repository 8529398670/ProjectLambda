// The search on the home screen: it looks through the docs of all of one's accounts. The host
// cannot do that, because a key reaches one account, so each is asked by itself.
const Find = {
	// How many docs it takes of each collection.
	MOST: 20,

	// The keys that it got so far, by account and app.
	pages: new Map(),

	forget() {
		this.pages.clear();
	},

	// search gives each doc that has the words, with the app and the account that it is in.
	async search( words , accounts , apps , isLate ) {
		const found = [];
		for ( const account of accounts ) {
			// Several apps can have the same collection. The first one opens its docs.
			const seen = new Set();
			for ( const app of apps.filter( ( { opens_as } ) => opens_as.includes( account.id ) ) ) {
				if ( isLate() ) return found;
				const page = await this.pageOf( app , account );
				for ( const collection of page.collections.filter( ( { id , text , name_field } ) => ( text.length > 0 || name_field ) && !seen.has( id ) ) ) {
					seen.add( collection.id );
					const docs = await this.ask( page , collection , words );
					found.push( ...docs.map( ( doc ) => ( { doc , collection , app , account } ) ) );
				}
			}
		}
		return found;
	},

	async pageOf( app , account ) {
		const place = `${account.id} ${app.slug}`;
		if ( !this.pages.has( place ) ) this.pages.set( place , await Page.openData( { app: app.slug , instance: account.instance.id , account: account.id } ) );
		return this.pages.get( place );
	},

	// ask looks in the fields that the collection has for that, or else in the one that names a doc.
	async ask( page , { name , text: fields , name_field } , text ) {
		const search = fields.length > 0 ? { text } : { text , fields: [ name_field ] };
		const envelope = await Docs.answer( page , { verb: "docs.query" , input: { collection: name , search , limit: this.MOST } } );
		// Without an index it is too large for that.
		if ( envelope.error?.code === "needs_index" && fields.length === 0 ) return [];
		if ( envelope.error ) throw new HostError( envelope.status , envelope.error );
		return envelope.result.items;
	},

	row( { doc , collection , app , account } , isOne ) {
		const name = Fields.nameOf( doc.data , collection.name_field ) || Text.get( "trash.no_name" );
		return Build.row( {
			icon: app.icon ?? "app",
			name,
			details: [ [ app.name , !isOne && Switch.nameOf( account ) ].filter( Boolean ).join( " · " ) ],
			open: () => {
				Page.wanted = { collection: collection.name , id: doc.id };
				return Switch.open( account.id , `/${app.slug}` );
			},
		} );
	},
};
