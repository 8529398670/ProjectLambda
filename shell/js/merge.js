// Making one account of two, for the owner: what would happen, the merge itself, and taking one apart
// while that is possible. What the host has for it is in src/carry/merge.rs.
const Merge = {
	// How often a doc can change again while a merge is taken apart.
	TRIES: 10,

	// of is the card on the page of one of the owner's own accounts. That one goes, and the other stays.
	async of( one ) {
		const { items } = await Transport.send( "accounts.list" );
		const others = items.filter( ( { id , is_over , instance } ) => id !== one.id && !is_over && !instance.is_test );
		if ( others.length === 0 || one.instance.is_test ) return null;
		const into = Build.select( others.map( ( { id , name , instance } ) => [ id , instance.id === one.instance.id ? name : `${name} · ${instance.name}` ] ) , others[ 0 ].id );
		return InstanceList.form( Text.get( "merge.heading" ) , Text.get( "merge.look" ) , async () => {
			const other = others.find( ( { id } ) => id === into.value );
			await Manage.enter( () => other.instance.id === one.instance.id ? this.preview( { from: one.id , into: other.id } ) : this.goThere( one , other ) );
		} , Build.line( Text.get( "merge.help" , { name: one.name } ) , "mb-3" ) , Build.field( Text.get( "merge.into" ) , into ) );
	},

	// goThere has the account move to where the other one is. The merge is a step of its own after that,
	// for which both have to be there.
	async goThere( one , other ) {
		const [ title , body ] = await Carry.preview( one , { account: one.id , to: other.instance.id , role: one.role } , other.instance );
		return [ title , Build.line( Text.get( "merge.first_move" , { name: one.name , into: other.name , instance: other.instance.name } ) , "mb-3" ) , body ];
	},

	// preview says what would happen, with what clashes and what is picked for it. Nothing has changed yet.
	async preview( wanted ) {
		const body = Build.make( "div" );
		const show = async () => {
			const plan = await Transport.send( "merges.plan" , wanted );
			if ( plan.from !== wanted.from || plan.into !== wanted.into ) throw Firsts.bad( "The host gave the preview of another merge." );
			body.replaceChildren( this.outcome( wanted , plan , show ) );
			return plan;
		};
		const { name , into_name } = await show();
		return [ Text.get( "merge.title" , { name , into: into_name } ) , body ];
	},

	outcome( wanted , plan , show ) {
		const names = { name: plan.name , into: plan.into_name };
		const field = ( label , places , now , set ) => {
			const pick = Build.select( places , now );
			pick.addEventListener( "change" , () => Screen.busy( pick , () => { set( pick.value ); return show(); } ) );
			return Build.field( label , pick );
		};
		const lines = [
			Text.get( "merge.docs" , { ...names , count: plan.docs } ),
			Text.get( "merge.same" ),
			Text.get( "merge.stops" , names ),
			plan.schedules > 0 && Text.get( "carry.schedules" , { count: plan.schedules } ),
			Text.get( "merge.back" ),
		];
		const roles = [ ...new Set( plan.roles ) ];
		const start = Build.button( Text.get( "merge.start" ) , async () => {
			await Owner.open();
			await Carry.begin( () => this.start( wanted , plan ) );
			Manage.leave( Text.get( "merge.done" , names ) );
		} , "btn-primary" );
		return Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ),
			roles.length > 1 && field( Text.get( "merge.role" ) , roles.map( ( role ) => [ role , PeopleList.roleName( role ) ] ) , plan.role , ( role ) => { wanted.role = role; } ),
			plan.lists > 0 && field( Text.get( "merge.rights" , { count: plan.lists } ) , [ [ "less" , Text.get( "merge.less" ) ] , [ "more" , Text.get( "merge.more" ) ] ] , plan.takes_more ? "more" : "less" , ( pick ) => { wanted.takes_more = pick === "more"; } ),
			Build.buttons( start ),
		);
	},

	async start( wanted , { went , preview } ) {
		await Transport.send( "merges.start" , { ...wanted , preview , went: [ await this.signed( went , wanted.from , wanted.into ) ] } );
		await Owner.catchUp();
	},

	// signed is the next text about where an account is, signed by the owner and by the account.
	async signed( texts , from , to ) {
		const chain = Went.read( texts , "account" ).get( from ) ?? [];
		if ( await Went.isOlder( from , chain ) ) throw new CannotOpen();
		const before = chain.at( -1 );
		const text = JSON.stringify( { kind: "account" , from , to , number: ( before?.number ?? 0 ) + 1 , previous: before?.hash ?? null } );
		const { newest , all } = await Keys.of( from );
		const sign = async ( key ) => Crypt.base64( await Crypt.sign( key , "merged.into" , [ text ] ) );
		const { key } = await Owner.signer( Owner.secret );
		return { text , signatures: [
			{ key_number: Owner.version.list.key_number , signature: await sign( key ) },
			{ account: from , key_number: newest , signature: await sign( all.get( newest ).signer ) },
		]};
	},

	// all is the card of those that can be taken apart, or nothing if there are none.
	async all() {
		const { items } = await Transport.send( "merges.list" );
		if ( items.length === 0 ) return null;
		return Build.card( Text.get( "merge.merges" ) , Build.rows( items.map( ( { id , name , into_name , at , until } ) => Build.row( {
			icon: "people",
			name: Text.get( "merge.one" , { name , into: into_name } ),
			details: [ this.day( at ) , Text.get( "merge.until" , { day: this.day( until ) } ) ],
			buttons: [ Devices.button( Text.get( "merge.apart" ) , () => Manage.enter( () => this.previewApart( id ) ) ) ],
		})) , "" ) );
	},

	day( time ) {
		return new Date( time ).toLocaleDateString( [] , { dateStyle: "medium" } );
	},

	// previewApart says what goes back, and which docs others lose by that.
	async previewApart( id ) {
		const plan = await Transport.send( "merges.plan" , { apart: id } );
		const names = { name: plan.name , into: plan.into_name };
		const shared = plan.shared.map( ( { collection , name } ) => Build.row( { icon: "collection" , name: name ?? Text.get( "history.something" ) , details: [ collection ] } ) );
		const lines = [
			Text.get( "merge.goes_back" , { ...names , count: plan.docs } ),
			Text.get( "merge.stays" , names ),
			Text.get( "merge.stopped" ),
			shared.length > 0 && Text.get( "merge.shared" , names ),
		];
		const apart = Build.button( Text.get( "merge.apart" ) , async () => {
			await Owner.open();
			await Carry.begin( () => this.apart( plan ) );
			Manage.leave( Text.get( "merge.is_apart" , names ) );
		} , "btn-primary" );
		return [ Text.get( "merge.apart_title" , names ) , Build.card( Text.get( "everyone.preview" ) , ...lines.filter( Boolean ).map( ( text ) => Build.line( text , "mb-2" ) ) , shared.length > 0 && Build.rows( shared , "" ) , Build.buttons( apart ) ) ];
	},

	// apart gives back what only a browser can, and then ends the merge. Somebody can change a doc in
	// between, which is given back again then.
	async apart( plan ) {
		const { id , from } = plan;
		await this.end( plan , async () => {
			// Others can have been given something more by now, and the owner has to see that first.
			const now = await Transport.send( "merges.plan" , { apart: id } );
			if ( now.preview !== plan.preview && now.shared.length > 0 ) throw new HostError( 409 , { code: "changed" , message: "" , source: "browser" } );
			return this.signed( now.went , from , from );
		});
	},

	// end gives the docs back and ends the merge with the text that `make` signs.
	async end( { id , into } , make ) {
		for ( let tries = this.TRIES; ; tries-- ) {
			const went = await make();
			const failed = await this.giveBack( { id , into } );
			if ( failed > 0 && !await Ask.show( Text.get( "merge.apart" ) , Text.get( "merge.rest" , { count: failed } ) , Text.get( "merge.apart" ) , Text.get( "ask.no" ) ) ) throw Sharing.saidNo();
			try {
				await Transport.send( "merges.apart" , { id , leaves_rest: failed > 0 , went: [ went ] } );
				return Owner.catchUp();
			} catch ( error ) {
				if ( error.code !== "changed" || tries <= 1 ) throw error;
			}
		}
	},

	// giveBack gives how many docs could not be signed again.
	async giveBack( { id , into } ) {
		const page = await Page.openAccount( into );
		const [ copies , failed , sent ] = [ new Map() , new Set() , new Set() ];
		const stateOf = ( { uuid , revision } ) => `${uuid} ${revision}`;
		for ( ; ; ) {
			const due = await Transport.send( "merges.due" , { id , without: [ ...failed ] } );
			if ( due.items.length === 0 ) return failed.size;
			// The same state again would go on for ever.
			for ( const { doc } of due.items ) if ( sent.has( stateOf( doc ) ) ) failed.add( doc.uuid );
			due.items = due.items.filter( ( { doc } ) => !failed.has( doc.uuid ) ).map( ( one ) => ( { ...one , id: one.doc.id } ) );
			const docs = await Carrying.seal( page , due , copies , failed );
			for ( const doc of docs ) sent.add( stateOf( doc ) );
			if ( docs.length > 0 ) await Transport.send( "merges.put" , { id , docs } );
		}
	},
};
