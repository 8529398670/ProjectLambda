// What somebody wants to hear, where and when. Every change is saved at once.
const NoticeChoices = {
	SERVICES: { pushover: "Pushover" , ipb: "iPB" },
	LOWEST: [ "low" , "normal" , "high" , "none" ],

	async show() {
		const box = Build.make( "div" , "shell-manage" );
		const draw = async () => {
			const now = await Transport.send( "notices.choices" );
			// This browser has to know of it itself.
			now.tells_names &&= await Firsts.of( "tells_names" , "here" ) === true;
			box.replaceChildren( ...[
				this.device( now , draw ),
				...now.services.map( ( one ) => this.service( one , draw ) ),
				this.quiet( now ),
				this.what( now ),
			].filter( Boolean ) );
		};
		await draw();
		return [ Text.get( "bell.choose" ) , box ];
	},

	save( input ) {
		return Transport.send( "notices.choose" , input );
	},

	// change saves something as soon as it is chosen.
	change( control , work ) {
		control.addEventListener( "change" , () => Screen.busy( control , work ) );
		return control;
	},

	device( { can_push , push_key , devices } , draw ) {
		const isOn = PushHere.isOn && devices.some( ( { is_this } ) => is_this );
		const inside = [];
		if ( !can_push ) inside.push( Build.line( Text.get( Device.isShared ? "bell.shared" : "bell.off_here" ) ) );
		else if ( !PushHere.isPossible && HomeScreen.isApple && !Device.isIcon() ) {
			inside.push( Build.line( Text.get( "bell.on_iphone" ) ) , Build.buttons( Build.button( Text.get( "home_screen.link" ) , () => Shell.visit( "/_host/home-screen" ) , "btn-primary" ) ) );
		} else if ( !PushHere.isPossible ) inside.push( Build.line( Text.get( "bell.not_possible" ) ) );
		else if ( isOn ) {
			inside.push( Build.line( Text.get( "bell.is_on" ) ) , Build.buttons( Build.button( Text.get( "bell.turn_off" ) , async () => {
				await PushHere.turnOff();
				await draw();
			})));
		} else {
			inside.push( Build.line( Text.get( "bell.is_off" ) ) , Build.buttons( Build.button( Text.get( "bell.turn_on" ) , async () => {
				await PushHere.turnOn( push_key );
				await draw();
			} , "btn-primary" ) ) );
		}
		return Build.card( Text.get( "bell.this_device" ) , ...inside );
	},

	service( { kind , is_set } , draw ) {
		const name = this.SERVICES[ kind ];
		const said = async ( key ) => {
			await this.save( { [ kind ]: key } );
			await draw();
		};
		if ( is_set ) return Build.card( name , Build.line( Text.get( "bell.service_on" , { name } ) ) , Build.buttons( Build.button( Text.get( "bell.turn_off" ) , () => said( "" ) ) ) );
		const key = Build.input();
		return Build.card( name , Build.field( Text.get( "bell.service_key" ) , key , Text.get( `bell.${kind}_help` ) ) , Build.buttons( Build.button( Text.get( "bell.turn_on" ) , () => said( key.value ) ) ) );
	},

	// quiet is for the hours in which only what is urgent gets through.
	quiet( { quiet } ) {
		const [ from , to ] = [ Build.input( quiet?.from ?? "22:00" , "time" ) , Build.input( quiet?.to ?? "07:00" , "time" ) ];
		let isOn = quiet !== null;
		const times = Build.make( "div" , "shell-times" , Build.field( Text.get( "bell.from" ) , from ) , Build.field( Text.get( "bell.to" ) , to ) );
		times.hidden = !isOn;
		const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
		const save = async () => { if ( from.value && to.value ) await this.save( { quiet: isOn && { from: from.value , to: to.value , zone } } ); };
		for ( const time of [ from , to ] ) this.change( time , save );
		const tick = Build.check( Text.get( "bell.quiet" ) , isOn , ( now ) => {
			isOn = now;
			times.hidden = !now;
			save().catch( ( error ) => Screen.explain( error ) );
		});
		return Build.card( Text.get( "bell.quiet_heading" ) , tick , times , Build.line( Text.get( "bell.quiet_help" ) , "form-text" ) );
	},

	// what has a choice for each app and each way that something can come.
	what( now ) {
		const senders = [
			...now.devices.map( ( { id , name , app , is_this } ) => [ id , [ is_this ? Text.get( "devices.this" ) : name ?? Text.get( "device.unknown" ) , app ].filter( Boolean ).join( " · " ) ] ),
			...now.services.filter( ( { is_set } ) => is_set ).map( ( { kind } ) => [ kind , this.SERVICES[ kind ] ] ),
		];
		const choice = ( of , sender , lowest ) => {
			const select = Build.select( this.LOWEST.map( ( one ) => [ one , Text.get( `bell.lowest_${one}` ) ] ) , lowest );
			return this.change( select , () => this.save( { of , sender , lowest: select.value } ) );
		};
		const all = [ ...now.apps , { id: "host" , name: Text.get( "bell.host" ) , lowest: now.host } ];
		const rows = all.map( ( { id , name , lowest } ) => Build.more( name , ...senders.map( ( [ sender , shown ] ) => Build.field( shown , choice( id , sender , lowest[ sender ] ) ) ) ) );
		const flag = ( name , isOn , valueOf ) => Build.check( Text.get( `bell.${name}` ) , isOn , ( value ) => this.save( valueOf( value ) ).catch( ( error ) => Screen.explain( error ) ) );
		return Build.card(
			Text.get( "bell.what_heading" ),
			senders.length > 0 ? Build.make( "div" , "mb-3" , ...rows ) : Build.line( Text.get( "bell.only_list" ) , "mb-3" ),
			flag( "not_looking" , !now.also_looking , ( isOn ) => ( { also_looking: !isOn } ) ),
			flag( "tells_names" , now.tells_names , ( isOn ) => {
				Bell.tellsNames = isOn;
				Firsts.keep( "tells_names" , "here" , isOn );
				return { tells_names: isOn };
			}),
			Build.line( Text.get( "bell.tells_names_help" ) , "form-text" ),
			senders.length > 0 && Build.buttons( Build.button( Text.get( "bell.test" ) , async () => {
				await Transport.send( "notices.test" );
				Manage.tell( Text.get( "bell.tested" ) );
			})),
		);
	},
};
