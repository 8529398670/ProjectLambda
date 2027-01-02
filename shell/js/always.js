// Lambdas that stay, on the Jobs screen of those who run an instance: which ones are on, how they
// are, and a form to switch one on with the collections it can use.
const AlwaysOn = {
	// How often the card is drawn again while it is on the screen, in milliseconds.
	LOOK_EVERY: 3000,

	ICONS: { off: "power" , runs: "check-circle" , starts: "hourglass-split" , stops: "hourglass-split" },

	// cards has one for each instance that one of these accounts runs, if there are such lambdas.
	async cards( accounts ) {
		const places = accounts.filter( ( { role , is_over } ) => !is_over && PeopleList.isAtLeast( role , "instance-admin" ) );
		return ( await Promise.all( places.map( ( place ) => this.card( place , places.length > 1 ) ) ) ).filter( Boolean );
	},

	async card( place , isNamed ) {
		const list = Build.make( "div" , "shell-rows" );
		const first = await this.load( place );
		if ( first.items.length === 0 ) return null;
		this.fill( list , place , first );
		this.watch( list , place , first );
		const { most , memory } = first;
		const about = Text.get( "always.body" , { most , memory: Build.bytes( memory ) } );
		return Build.card( Text.get( isNamed ? "always.of" : "always.heading" , { instance: place.instance.name } ) , Build.line( about , "mb-3" ) , list );
	},

	load: ( place ) => Transport.send( "always.list" , { instance: place.instance.id } ),

	fill( list , place , { items } ) {
		list.replaceChildren( ...items.map( ( one ) => this.row( list , place , one ) ) );
	},

	// watch draws the rows again when something has changed.
	async watch( list , place , shown ) {
		const turn = Shell.turn;
		for ( let before = JSON.stringify( shown.items ); ; ) {
			await new Promise( ( resolve ) => { setTimeout( resolve , this.LOOK_EVERY ); } );
			if ( turn !== Shell.turn ) return;
			const now = await this.load( place ).catch( () => null );
			if ( turn !== Shell.turn ) return;
			if ( !now || JSON.stringify( now.items ) === before ) continue;
			before = JSON.stringify( now.items );
			// A button that waits for its second press stays.
			if ( !list.contains( document.activeElement ) ) this.fill( list , place , now );
		}
	},

	row( list , place , one ) {
		const { state , is_on } = one;
		const problem = [ "waits" , "no_person" , "no_collection" , "no_room" ].includes( state );
		const words = Text.get( `always.${state}` );
		const may = Object.entries( one.collections ?? {} ).map( ( [ name , does ] ) => `${name}: ${Text.get( `schedules.can_${does}` )}` );
		const off = async () => {
			await Transport.send( "always.save" , { instance: place.instance.id , lambda: one.lambda , is_on: false } );
			this.fill( list , place , await this.load( place ) );
			Manage.tell( Text.get( "always.is_off" ) );
		};
		return Build.row( {
			icon: problem ? "exclamation-triangle" : this.ICONS[ state ],
			name: one.lambda,
			details: [
				!problem && words,
				one.description,
				is_on && Text.get( "always.for" , { person: one.person ?? Text.get( "always.nobody" ) , time: Build.time( one.since ) } ),
				is_on && may.join( " · " ),
				state === "waits" && Text.get( "always.next" , { time: Build.time( one.next_at ) } ),
				Text.get( "always.memory" , { memory: Build.bytes( one.memory ) } ),
			],
			problem: problem && ( state === "waits" ? Text.get( "always.waits" , { count: one.failures , reason: one.reason } ) : words ),
			buttons: [
				Build.button( Text.get( is_on ? "always.change" : "always.on" ) , () => Manage.enter( () => this.form( place , one ) ) , Schedules.SMALL ),
				is_on && Build.button( Text.get( "always.off_button" ) , off , Schedules.SMALL ),
			],
		});
	},

	// form picks what one can do with each of its collections, and switches it on. What it lists is
	// picked already.
	form( place , one ) {
		const fields = Object.entries( one.can ).map( ( [ name , most ] ) => {
			const kinds = Schedules.CAN.filter( ( kind ) => most === "change" || kind === "no" || kind === most );
			const now = one.is_on ? one.collections[ name ] ?? "no" : most;
			const select = Build.select( kinds.map( ( kind ) => [ kind , Text.get( `schedules.can_${kind}` ) ] ) , now );
			return { name , select , field: Build.field( name , select ) };
		});
		return [ one.lambda , InstanceList.form( "" , Text.get( one.is_on ? "always.again" : "always.on" ) , async () => {
			const collections = Object.fromEntries( fields.map( ( { name , select } ) => [ name , select.value ] ).filter( ( [ , does ] ) => does !== "no" ) );
			await Transport.send( "always.save" , { instance: place.instance.id , lambda: one.lambda , is_on: true , collections } );
			Manage.leave( Text.get( "always.is_on" ) );
		},
			Build.line( Text.get( "always.about" , { instance: place.instance.name } ) , "mb-3" ),
			fields.length > 0 && Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , Text.get( "always.can" ) ) , ...fields.map( ( { field } ) => field ) ),
		)];
	},
};
