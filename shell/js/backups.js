// The Backups screen: the keys that open them, what there is, and why there is no newer one.
const BackupList = {
	HEADING: "backups.heading",

	async show() {
		const found = await Transport.send( "backups.list" );
		// Without a place there are none, and nothing else to say about them.
		if ( !found.to && found.items.length === 0 ) return [ Build.card( Text.get( "backups.all" ) , ...this.all( found ) ) ];
		return [
			found.problem && Build.make( "p" , "alert alert-warning" , Text.get( "backups.problem" , { problem: Build.sentence( found.problem ) } ) ),
			Build.card( Text.get( "backups.keys" ) , ...this.keys( found ) ),
			Build.card( Text.get( "backups.all" ) , ...this.all( found ) ),
			Build.card( Text.get( "backups.test" ) , ...this.test( found ) ),
		];
	},

	test( { test_machine: machine , tested , restored } ) {
		const said = () => {
			if ( !machine ) return Text.get( "backups.test_none" );
			if ( !tested ) return Text.get( "backups.test_waiting" , { machine } );
			const { at , minutes , problem } = tested;
			return Text.get( problem ? "backups.test_bad" : "backups.test_good" , { machine , time: Build.time( at ) , minutes , problem: problem && Build.sentence( problem ) } );
		};
		return [
			Build.line( said() , "" ),
			restored && Build.line( Text.get( "backups.restored" , { at: Build.time( restored.at ) , moment: Build.time( restored.moment ) } ) , "small text-body-secondary mt-2" ),
		];
	},

	keys( { keys_since , is_code_wanted , older_keys } ) {
		return [
			Build.line( keys_since ? Text.get( "backups.keys_since" , { time: Build.time( keys_since ) } ) : Text.get( "backups.no_keys" ) , "" ),
			...older_keys.map( ( { since , until } ) => Build.line( Text.get( until ? "backups.older_keys" : "backups.older_keys_long" , { since: Build.time( since ) , until: until && Build.time( until ) } ) , "mt-2" ) ),
			Build.line( Text.get( keys_since ? "backups.new_keys" : "backups.make_keys" ) , "small text-body-secondary mt-2" ),
			is_code_wanted && this.code( async () => {
				Manage.said = Text.get( "backups.confirmed" );
				await Shell.open();
			} ),
		];
	},

	// code is where the code of the saved keys is typed. `confirmed` runs once it was right.
	code( confirmed ) {
		const input = Build.input();
		Object.assign( input , { required: true , maxLength: 40 } );
		input.setAttribute( "autocapitalize" , "characters" );
		const button = Build.make( "button" , "btn btn-primary" , Text.get( "backups.confirm" ) );
		const form = Build.make( "form" , "mt-3" , Build.field( Text.get( "backups.code" ) , input , Text.get( "backups.code_help" ) ) , button );
		form.autocomplete = "off";
		form.addEventListener( "submit" , ( event ) => {
			event.preventDefault();
			Screen.busy( button , async () => {
				await Transport.send( "keys.confirm" , { code: input.value } );
				await confirmed();
			} );
		} );
		return form;
	},

	all( { to , keys_since , is_wanted , asked_at , waiting , bytes , items } ) {
		if ( !to ) return [ Build.line( Text.get( "backups.no_place" ) , "" ) ];
		const rows = items.map( ( { at , files , bytes , is_there } ) => Build.row( {
			icon: "archive" , name: Build.time( at ) , details: [ Text.get( "backups.one" , { files , bytes: Build.bytes( bytes ) } ) ] , problem: !is_there && Text.get( "backups.lost" ),
		} ) );
		return [
			Build.line( Text.get( "backups.place" , { to , bytes: Build.bytes( bytes ) } ) , "mb-3" ),
			Build.rows( rows , Text.get( "backups.none" ) ),
			waiting > 0 && Build.line( Text.get( "backups.waiting" , { waiting } ) , "small text-body-secondary mt-2" ),
			Build.line( asked_at ? Text.get( "backups.asked" , { time: Build.time( asked_at ) } ) : Text.get( "backups.never_asked" ) , "small text-body-secondary mt-2" ),
			keys_since && ( is_wanted ? Build.line( Text.get( "backups.wanted" ) , "mt-2" ) : Build.buttons( Build.button( Text.get( "backups.start" ) , () => this.start() ) ) ),
		];
	},

	async start() {
		const { problem } = await Transport.send( "backups.start" );
		Manage.said = problem ?? Text.get( "backups.started" );
		await Shell.open();
	},
};
