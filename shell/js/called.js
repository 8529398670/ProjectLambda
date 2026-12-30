// What people and groups are called. Nobody signs that, so a dishonest host could swap two names, and
// what is for one of them would go to the other. This browser remembers what it heard first, and asks
// before somebody gets something under another name.
const Called = {
	// Names that this tab heard and that do not fit, by the UUID of who has them: { name , before , instance }.
	// Without `before`, somebody else is known by that name. What a page saw stays in doubt, also if the host
	// says something else later.
	doubts: new Map(),

	// Letters and digits that look like another one, after what `lookOf` does.
	ALIKE: new Map( Object.entries( { "0": "o" , "1": "l" , "i": "l" , "|": "l" , "ı": "l" , "ɑ": "a" , "ɡ": "g" , "а": "a" , "в": "b" , "с": "c" , "ԁ": "d" , "е": "e" , "һ": "h" , "н": "h" , "і": "l" , "ӏ": "l" , "ј": "j" , "к": "k" , "м": "m" , "о": "o" , "р": "p" , "ԛ": "q" , "ѕ": "s" , "т": "t" , "ԝ": "w" , "х": "x" , "у": "y" , "α": "a" , "β": "b" , "ε": "e" , "η": "n" , "ι": "l" , "κ": "k" , "μ": "u" , "ν": "v" , "ο": "o" , "ρ": "p" , "τ": "t" , "υ": "u" , "χ": "x" , "ζ": "z" } ) ),

	// lookOf gives the same text for two names that look the same.
	lookOf( name ) {
		const plain = name.normalize( "NFKD" ).replaceAll( /[\p{M}\p{C}\p{Default_Ignorable_Code_Point}]/gu , "" ).replaceAll( /\s+/gu , " " ).trim().toLowerCase();
		return Array.from( plain , ( one ) => this.ALIKE.get( one ) ?? one ).join( "" ).replaceAll( "rn" , "m" );
	},

	// hear takes what the host says of people and groups of an instance: { id , name }. Only one group is
	// everyone there, whatever the host says of others.
	async hear( instance , items ) {
		const everyone = ListText.isId( instance ) ? Crypt.listFor( "list.everyone" , [ instance ] ) : null;
		for ( const one of items ) {
			if ( one.id === everyone ) one.is_everyone = true; else if ( one.is_everyone ) one.is_everyone = false;
			if ( ( one.name ?? null ) !== null && typeof one.name !== "string" ) throw Firsts.bad( "The host gave a name that is no text." );
		}
		await this.note( instance , items.filter( ( { id , name , is_everyone } ) => ListText.isId( id ) && name && !is_everyone ) );
	},

	// ownOf is under what the name of an own account is remembered. It goes with that of its instance.
	ownOf: ( id ) => `own ${id}`,

	hearOwn( accounts ) {
		return this.note( "own" , accounts.map( ( { id , name , instance } ) => ( { id: this.ownOf( id ) , name: `${name} · ${instance}` } ) ) );
	},

	// sureOwn asks before something opens these own accounts if one of their names does not fit.
	sureOwn( accounts ) {
		return this.sure( null , accounts.map( ( { id } ) => this.ownOf( id ) ) );
	},

	// placeOf is under what the name of an instance is remembered.
	placeOf: ( id ) => `place ${id}`,

	hearPlaces( places ) {
		return this.note( "places" , places.map( ( { id , name } ) => ( { id: this.placeOf( id ) , name } ) ) );
	},

	// learnPlace is for a new name that somebody gave an instance here. `own` are the person's accounts there.
	async learnPlace( id , name , own = [] ) {
		await this.learn( "places" , this.placeOf( id ) , name );
		for ( const account of own ) await this.learn( "own" , this.ownOf( account.id ) , `${account.name} · ${name}` );
	},

	async note( instance , named ) {
		if ( named.length === 0 || Visits.here ) return;
		const known = await Firsts.of( "called" , "all" ) ?? {};
		if ( named.every( ( { id , name } ) => known[ id ]?.name === name ) ) return;
		await navigator.locks.request( "lambda-called" , async () => {
			const all = { ...await Firsts.of( "called" , "all" ) };
			const taken = new Set( Object.values( all ).filter( ( one ) => one.instance === instance ).map( ( { name } ) => this.lookOf( name ) ) );
			let isNew = false;
			for ( const { id , name } of named ) {
				const before = all[ id ]?.name;
				if ( before === name ) continue;
				if ( before || taken.has( this.lookOf( name ) ) ) {
					this.doubts.set( id , { name , before , instance } );
					continue;
				}
				all[ id ] = { name , instance };
				taken.add( this.lookOf( name ) );
				isNew = true;
			}
			if ( isNew ) await Firsts.keep( "called" , "all" , all );
		});
	},

	// learn is for a name that somebody gives in this browser. One that looks like another one there stays in
	// doubt, because a page can give a group any name.
	async learn( instance , id , name ) {
		await navigator.locks.request( "lambda-called" , async () => {
			const { [ id ]: _ , ...all } = { ...await Firsts.of( "called" , "all" ) };
			const isTaken = Object.values( all ).some( ( one ) => one.instance === instance && this.lookOf( one.name ) === this.lookOf( name ) );
			if ( isTaken ) this.doubts.set( id , { name , instance , isOurs: true } );
			else {
				all[ id ] = { name , instance };
				this.doubts.delete( id );
			}
			await Firsts.keep( "called" , "all" , all );
		});
	},

	// forgetOne is for what was deleted here, so that something else can have its name.
	async forgetOne( id ) {
		await navigator.locks.request( "lambda-called" , async () => {
			const { [ id ]: _ , ...all } = { ...await Firsts.of( "called" , "all" ) };
			this.doubts.delete( id );
			await Firsts.keep( "called" , "all" , all );
		});
	},

	// hasTwin says whether this has the name of something else here, and no other name than before.
	hasTwin( id ) {
		return this.doubts.has( id ) && !this.doubts.get( id ).before;
	},

	// say gives a name for a question, with what is odd about it.
	say( id , name ) {
		const doubt = this.doubts.get( id );
		return doubt ? this.tell( doubt ) : name;
	},

	tell( doubt ) {
		if ( doubt.isOurs ) return Text.get( "called.twin" , { name: doubt.name } );
		return doubt.before ? Text.get( "called.before" , { name: doubt.name , before: doubt.before } ) : Text.get( "called.another" , { name: doubt.name } );
	},

	// sure asks before something is for these if one of their names does not fit. A yes counts from then on, for
	// the name that was asked about. The host can say another one meanwhile, and then it asks again.
	async sure( page , ids ) {
		for ( ;; ) {
			const odd = [ ...new Set( ids ) ].filter( ( id ) => this.doubts.has( id ) ).map( ( id ) => ( { id , ...this.doubts.get( id ) } ) );
			if ( odd.length === 0 ) return;
			const names = Sharing.join( odd.map( ( doubt ) => this.tell( doubt ) ) );
			const isYes = await Ask.show( Text.get( "called.heading" ) , Text.get( odd.every( ( { isOurs } ) => isOurs ) ? "called.ask_twin" : "called.ask" , { names } ) , Text.get( "called.it_is" ) , Text.get( "ask.no" ) , page ? { by: page } : undefined );
			if ( !isYes ) throw Sharing.saidNo( isYes === false );
			await navigator.locks.request( "lambda-called" , async () => {
				const all = { ...await Firsts.of( "called" , "all" ) };
				for ( const { id , name , instance } of odd ) {
					if ( this.doubts.get( id )?.name !== name ) continue;
					all[ id ] = { name , instance };
					this.doubts.delete( id );
				}
				await Firsts.keep( "called" , "all" , all );
			});
		}
	},
};
