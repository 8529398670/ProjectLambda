// The Security screen: how private or how convenient everything is, for the host, for an instance
// and for a person. The owner's key signs it here, because the host only follows it.
const Security = {
	HEADING: "security.heading",

	// How long the screen waits for another change before it asks what would become different.
	WAIT: 250,

	LEVELS: [ "private" , "balanced" , "convenient" ],
	// What can be picked besides, with what is there to pick. What else a pick can say does nothing
	// yet, so it is not here.
	DETAILS: [ "host_access" , "key_access" , "owner_recovery" , "show_recovery" ],

	async show() {
		await InstanceList.checkKeys();
		const found = await Transport.send( "security.read" );
		const all = await this.all( found );
		const seen = await Store.kept( "pick" , "newest" );
		const last = all.at( -1 );
		if ( seen && ( !last || Picks.isBefore( last , seen ) ) ) return [ this.older( all , seen ) ];
		if ( last && last.hash !== seen?.hash ) await Picks.remember( all );
		const { host , instances , people } = last?.pick ?? { host: { level: "balanced" } , instances: [] , people: [] };
		const draft = structuredClone( { host , instances , people } );
		const names = new Map( [ ...found.instances , ...found.people ].map( ( { id , name } ) => [ id , name ] ) );
		const state = { found , last , draft , names , before: JSON.stringify( draft ) };
		return this.screen( state );
	},

	// all gives every version, if the owner's key signed the newest.
	async all( { pick } ) {
		if ( !pick ) return [];
		const { key_number: number , sign } = Owner.version.list;
		try {
			return await Picks.follow( pick.versions , { number , sign } );
		} catch ( error ) {
			if ( !( error instanceof CannotOpen ) ) throw error;
			throw new HostError( 409 , { code: "not_signed" , message: Text.get( "security.not_signed" ) , source: "browser" } );
		}
	},

	// older is for a host that knows less than this browser, as after a backup was put back. The
	// versions that it lost are signed again as they were, so nobody else notices anything.
	older( all , { texts } ) {
		const number = Owner.version.list.key_number;
		const lost = texts.slice( all.length );
		const canPut = lost.length > 0 && all.every( ( { text } , at ) => text === texts[ at ] ) && Picks.unpack( lost ).every( ( { pick } ) => pick.key_number === number );
		const put = async () => {
			const { key } = await Owner.signer( Owner.secret );
			for ( const text of lost ) await Transport.send( "security.save" , { text , signature: Crypt.base64( await Crypt.sign( key , "encryption.pick" , [ text ] ) ) } );
			await Shell.open();
		};
		return Build.card( Text.get( "security.older_heading" ) , Build.line( Text.get( "security.older" ) , "" ) , canPut && Build.buttons( Build.button( Text.get( "security.put_back" ) , put , "btn-primary" ) ) );
	},

	screen( state ) {
		const { found , draft } = state;
		const [ changes , own ] = [ Build.make( "div" , "" ) , Build.make( "div" , "" ) ];
		changes.setAttribute( "role" , "status" );
		const save = Build.button( Text.get( "editor.save" ) , () => this.save( state , draft ) , "btn-primary" );
		const isChanged = () => JSON.stringify( draft ) !== state.before;
		let turn = 0;
		const look = async () => {
			const mine = ++turn;
			save.disabled = true;
			if ( !isChanged() ) {
				changes.replaceChildren( Build.line( Text.get( "security.same" ) ) );
				return;
			}
			changes.replaceChildren( Build.line( Text.get( "security.looking" ) ) );
			await new Promise( ( resolve ) => { setTimeout( resolve , this.WAIT ); } );
			if ( mine !== turn ) return;
			try {
				const { instances } = await Transport.send( "security.preview" , { text: this.textOf( state , draft ) } );
				if ( mine !== turn ) return;
				changes.replaceChildren( ...this.differences( instances ) );
				save.disabled = false;
			} catch ( error ) {
				if ( mine === turn ) changes.replaceChildren( Build.line( Screen.sayingOf( error ) , "text-danger" ) );
			}
		};
		const drawOwn = () => { own.replaceChildren( ...this.own( state , () => { drawOwn(); look(); } ) ); };
		drawOwn();
		look();
		Manage.draft = { isChanged };
		return [
			found.asked && this.asked( state ),
			Build.card( Text.get( "security.for_all" ) , Build.line( Text.get( "security.body" ) , "mb-3" ) , this.form( draft.host , true , look ) ),
			Build.card( Text.get( "security.own" ) , own ),
			Build.card( Text.get( "security.changes" ) , changes , Build.buttons( save ) ),
		];
	},

	// asked is for a level that somebody wrote in config.yaml by hand.
	asked( state ) {
		const { found: { asked } , last } = state;
		const { host , instances , people } = last?.pick ?? { host: {} , instances: [] , people: [] };
		const use = Build.button( Text.get( "security.asked_yes" ) , () => this.save( state , { host: { ...host , level: asked } , instances , people } ) , "btn-primary" );
		const keep = Build.button( Text.get( "security.asked_no" ) , () => this.save( state , { host: { level: "balanced" , ...host } , instances , people } ) );
		return Build.card( Text.get( "security.asked_heading" ) , Build.line( Text.get( "security.asked" , { level: Text.get( `security.${asked}` ) } ) , "" ) , Build.buttons( use , keep ) );
	},

	// form has the three levels and the details of one place. `picked` is changed as they are.
	form( picked , isHost , changed ) {
		const name = `level-${Transport.newId()}`;
		const levels = [ ...isHost ? [] : [ "" ] , ...this.LEVELS ];
		const place = Build.make( "div" , "" );
		const details = Build.make( "div" , "" );
		const set = ( field , value ) => {
			if ( value ) picked[ field ] = value; else delete picked[ field ];
			draw();
			changed();
		};
		const draw = () => {
			const usual = Pick.LEVELS[ picked.level ];
			details.replaceChildren( ...this.DETAILS.map( ( field ) => {
				const first = usual ? Text.get( "security.as_level" , { value: Text.get( `security.${field}_${usual[ field ]}` ) } ) : Text.get( "security.as_above" );
				const select = Build.select( [ [ "" , first ] , ...Pick.DETAILS[ field ].map( ( value ) => [ value , Text.get( `security.${field}_${value}` ) ] ) ] , picked[ field ] ?? "" );
				select.addEventListener( "change" , () => {
					set( field , select.value );
					details.querySelectorAll( "select" )[ this.DETAILS.indexOf( field ) ].focus();
				});
				return Build.field( Text.get( `security.${field}` ) , select , Text.get( `security.${field}_help` ) );
			}));
			const [ access , recovery ] = [ "host_access" , "owner_recovery" ].map( ( field ) => picked[ field ] ?? usual?.[ field ] );
			if ( access === "all" && recovery === "off" ) details.append( Build.line( Text.get( "security.settled" ) , "alert alert-warning" ) );
		};
		place.append( ...levels.map( ( level ) => {
			const input = Build.make( "input" , "form-check-input" );
			Object.assign( input , { type: "radio" , name , value: level , checked: level === ( picked.level ?? "" ) , id: `${name}-${level}` } );
			input.addEventListener( "change" , () => set( "level" , level ) );
			const label = Build.make( "label" , "form-check-label" , Build.make( "strong" , "" , Text.get( `security.${level || "follows"}` ) ) , Build.line( Text.get( `security.${level || "follows"}_help` ) ) );
			label.htmlFor = input.id;
			return Build.make( "div" , "form-check mb-3" , input , label );
		}));
		draw();
		const more = Build.more( Text.get( "security.details" ) , details );
		more.open = this.DETAILS.some( ( field ) => picked[ field ] );
		const group = Build.make( "fieldset" , "" , Build.make( "legend" , "visually-hidden" , Text.get( "security.level" ) ) , place , more );
		return group;
	},

	// own lists the instances and people with a pick of their own, and offers the others.
	own( state , changed ) {
		const { draft , found , names } = state;
		const rows = [ [ "instances" , "buildings" ] , [ "people" , "person" ] ].flatMap( ( [ kind , icon ] ) => draft[ kind ].map( ( one ) => {
			const { id , ...picked } = one;
			const remove = Build.button( Text.get( "security.remove" ) , () => {
				draft[ kind ] = draft[ kind ].filter( ( other ) => other !== one );
				changed();
			});
			return Build.make( "div" , "mb-3" , Build.row( { icon , name: names.get( id ) ?? Text.get( "security.gone" ) , details: [ this.said( picked ) ] , buttons: [ remove ] } ) , this.form( one , false , changed ) );
		}));
		const left = [ "instances" , "people" ].flatMap( ( kind ) => found[ kind ].filter( ( { id } ) => !draft[ kind ].some( ( one ) => one.id === id ) ).map( ( one ) => [ `${kind} ${one.id}` , Text.get( `security.of_${kind}` , { name: one.name , instances: Sharing.join( one.instances ?? [] ) } ) ] ) );
		const select = Build.select( [ [ "" , Text.get( "security.add" ) ] , ...left ] );
		select.addEventListener( "change" , () => {
			const [ kind , id ] = select.value.split( " " );
			if ( !id ) return;
			// It begins with what is stricter for whoever is chosen.
			draft[ kind ].push( { id , level: "private" } );
			changed();
		});
		return [ Build.line( Text.get( "security.own_help" ) , "mb-3" ) , ...rows , left.length > 0 && Build.field( Text.get( "security.add_label" ) , select ) ].filter( Boolean );
	},

	// said is one line for what is picked in one place.
	said( { level , ...details } ) {
		const parts = [ level && Text.get( `security.${level}` ) , ...this.DETAILS.filter( ( field ) => details[ field ] ).map( ( field ) => Text.get( `security.${field}_${details[ field ]}` ) ) ];
		return parts.filter( Boolean ).join( ", " );
	},

	// differences says what another pick would change, by instance.
	differences( instances ) {
		if ( instances.length === 0 ) return [ Build.line( Text.get( "security.nothing" ) ) ];
		return instances.map( ( { name , people , collections , lambdas , keys } ) => {
			const lines = [];
			for ( const [ field , values ] of this.DETAILS.flatMap( ( field ) => this.byChange( people , field ) ) ) {
				for ( const [ to , who ] of values ) lines.push( Text.get( `security.becomes_${field}_${to}` , { names: Sharing.join( who ) } ) );
			}
			for ( const { name: collection , closes , opens , shuts } of collections ) {
				for ( const [ what , count ] of Object.entries( { closes , opens , shuts } ) ) if ( count > 0 ) lines.push( Text.get( `security.${what}` , { count , name: collection } ) );
			}
			if ( lambdas.length > 0 ) lines.push( Text.get( "security.lambdas" , { names: Sharing.join( lambdas ) } ) );
			if ( keys.length > 0 ) lines.push( Text.get( "security.keys" , { names: Sharing.join( keys ) } ) );
			return Build.make( "div" , "mb-3" , Build.make( "h3" , "h6" , name ) , Build.make( "ul" , "mb-0" , ...lines.map( ( line ) => Build.make( "li" , "" , line ) ) ) );
		});
	},

	// byChange gives who gets which value of one detail.
	byChange( people , field ) {
		const values = new Map();
		for ( const one of people.filter( ( person ) => person[ field ] ) ) {
			const [ , to ] = one[ field ];
			values.set( to , [ ...values.get( to ) ?? [] , one.name ] );
		}
		return values.size > 0 ? [ [ field , values ] ] : [];
	},

	// textOf is what would be signed. Whatever says nothing any more is left out.
	textOf( { last } , picked ) {
		return Picks.textOf( this.clean( picked ) , last , Owner.version.list.key_number );
	},

	clean( { host , instances , people } ) {
		const own = ( all ) => all.filter( ( one ) => Object.keys( one ).length > 1 );
		return { host , instances: own( instances ) , people: own( people ) };
	},

	async save( state , picked ) {
		for ( let left = Owner.TRIES; left > 0; left-- ) {
			await Owner.catchUp();
			const signed = await Picks.write( this.clean( picked ) , state.last , Owner.version.list.key_number , Owner.secret );
			try {
				const { is_shown: isShown } = await Transport.send( "security.save" , signed );
				Manage.draft = null;
				Manage.said = Text.get( isShown ? "security.saved" : "security.saved_only" );
				await Shell.open();
				return;
			} catch ( error ) {
				if ( error.code !== "changed" ) throw error;
				// Another tab can have picked something else. The person has to see that first.
				const now = ( await this.all( await Transport.send( "security.read" ) ) ).at( -1 );
				if ( now?.hash !== state.last?.hash && !this.isSame( now , state.last ) ) throw error;
				state.last = now;
			}
		}
		throw Owner.changed();
	},

	// isSame says whether two versions pick the same. A new owner key signs a new version.
	isSame( one , other ) {
		const said = ( version ) => version && JSON.stringify( [ version.pick.host , version.pick.instances , version.pick.people ] );
		return said( one ) === said( other );
	},
};
