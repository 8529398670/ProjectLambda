// Webhooks of an instance: addresses of other services that hear when a job has ended.
const Webhooks = {
	async card( place ) {
		const { items } = await Transport.send( "webhooks.list" , { instance: place.id } );
		const rows = items.map( ( one ) => this.row( one , place ) );
		const add = Build.button( Text.get( "webhooks.add" ) , () => Manage.enter( () => this.form( place ) ) );
		return Build.card( Text.get( "webhooks.heading" ) , Build.line( Text.get( "webhooks.body" ) , "mb-3" ) , Build.rows( rows , Text.get( "webhooks.none" ) ) , Build.buttons( add ) );
	},

	row( one , place ) {
		const about = { instance: place.id , name: one.name };
		const again = async () => row.closest( ".card" ).replaceWith( await this.card( place ) );
		const row = Build.row( {
			icon: "send",
			name: one.name,
			details: [ one.address , one.at && !one.wrong && Text.get( "webhooks.sent" , { time: Build.time( one.at ) } ) ],
			problem: one.wrong && Text.get( "webhooks.failed" , { time: Build.time( one.at ) , reason: one.wrong } ),
			buttons: [
				Build.button( Text.get( "webhooks.test" ) , async () => {
					const { wrong } = await Transport.send( "webhooks.test" , about );
					await again();
					Manage.tell( wrong ? "" : Text.get( "webhooks.arrived" ) );
				} , Schedules.SMALL ),
				Build.button( Text.get( "webhooks.change" ) , () => Manage.enter( () => this.form( place , one ) ) , Schedules.SMALL ),
				Devices.button( "webhooks.remove" , async () => {
					await Transport.send( "webhooks.remove" , about );
					await again();
				}),
			],
		});
		return row;
	},

	form( place , one ) {
		const name = Object.assign( InstanceList.name( one?.name ?? "" ) , { pattern: "[a-z0-9_\\-]+" , readOnly: one !== undefined } );
		const address = Object.assign( Build.input( one?.address ?? "https://" , "url" ) , { required: true } );
		let isNew = false;
		const holder = Build.make( "div" );
		holder.append( InstanceList.form( "" , Text.get( "editor.save" ) , async () => {
			const { secret } = await Transport.send( "webhooks.save" , { instance: place.id , name: name.value , address: address.value.trim() , ...isNew && { new_secret: true } } );
			if ( secret ) holder.replaceChildren( this.secret( secret ) ); else Manage.leave( Text.get( "editor.saved" ) );
		},
			Build.field( Text.get( "webhooks.name" ) , name , Text.get( "webhooks.name_help" ) ),
			Build.field( Text.get( "webhooks.address" ) , address , Text.get( "webhooks.address_help" ) ),
			one && Build.check( Text.get( "webhooks.new_secret" ) , false , ( isOn ) => { isNew = isOn; } ),
		));
		return [ Text.get( one ? "webhooks.change" : "webhooks.add" ) , holder ];
	},

	// secret shows one the only time that it can be seen.
	secret( secret ) {
		return this.copied( secret , Text.get( "webhooks.secret" ) , Text.get( "webhooks.secret_help" ) );
	},

	// copied is a card with something long to copy, its label and a help.
	copied( text , label , help ) {
		const field = Object.assign( Build.input( text ) , { readOnly: true } );
		field.classList.add( "shell-link" );
		field.addEventListener( "focus" , () => field.select() );
		const copy = Build.button( Text.get( "account.copy" ) , () => Screen.copy( copy , text , field ) , "btn-primary" );
		return Build.card( "" , Build.field( label , field , help ) , Build.buttons( copy ) );
	},
};

// Hooks are the other way around: addresses here that other services send something to, and the
// lambda that gets it. Only the owner has them.
const Hooks = {
	async card( place , accounts ) {
		const { items } = await Transport.send( "hooks.list" , { instance: place.id } );
		const own = accounts.filter( ( { instance , is_over } ) => instance.id === place.id && !is_over );
		const rows = items.map( ( one ) => this.row( one , place , accounts , own ) );
		const add = own.length > 0 && Build.button( Text.get( "hooks.add" ) , () => Manage.enter( () => this.form( own ) ) );
		return Build.card( Text.get( "hooks.heading" ) , Build.line( Text.get( "hooks.body" ) , "mb-3" ) , Build.rows( rows , Text.get( "hooks.none" ) ) , add && Build.buttons( add ) );
	},

	row( one , place , accounts , own ) {
		const about = { instance: place.id , name: one.name };
		const again = async () => row.closest( ".card" ).replaceWith( await this.card( place , accounts ) );
		const isMine = own.some( ( { id } ) => id === one.account );
		const row = Build.row( {
			icon: "box-arrow-in-down",
			name: one.name,
			details: [
				[ one.lambda , one.app_name ?? Text.get( "schedules.no_app" ) ].join( " · " ),
				one.is_off && Text.get( "hooks.is_off" ),
				one.came_at && Text.get( "hooks.came" , { time: Build.time( one.came_at ) } ),
				one.old_until && Text.get( "hooks.old" , { time: Build.time( one.old_until ) } ),
			],
			problem: Schedules.isRefused( one ) && Text.get( "schedules.not_allowed" ),
			buttons: [
				Schedules.isRefused( one ) && isMine && Build.button( Text.get( "schedules.allow" ) , async () => {
					await Granting.askAllowed( one );
					await again();
				} , Schedules.SMALL ),
				Build.button( Text.get( "hooks.show" ) , () => Manage.enter( async () => {
					const { address } = await Transport.send( "hooks.address" , about );
					return [ one.name , this.shown( address ) ];
				}) , Schedules.SMALL ),
				Devices.button( "hooks.renew" , async () => {
					const { address } = await Transport.send( "hooks.renew" , about );
					await Manage.enter( () => [ one.name , this.shown( address ) ] );
				}),
				isMine && Build.button( Text.get( "webhooks.change" ) , () => Manage.enter( () => this.form( own , one ) ) , Schedules.SMALL ),
				Devices.button( "webhooks.remove" , async () => {
					await Transport.send( "hooks.remove" , about );
					if ( isMine && one.right ) await Granting.tellStopped( [ one.account ] , one.right.id , null , one.right.is_signed );
					await again();
				}),
			],
		});
		return row;
	},

	shown( address ) {
		return Webhooks.copied( address , Text.get( "hooks.address" ) , Text.get( "hooks.address_help" ) );
	},

	async form( own , one ) {
		const name = Object.assign( InstanceList.name( one?.name ?? "" ) , { pattern: "[a-z0-9_\\-]+" , readOnly: one !== undefined } );
		const chooser = await Schedules.chooser( own , one );
		const heading = Text.get( one ? "webhooks.change" : "hooks.add" );
		if ( chooser.hasNone() ) return [ heading , Build.card( "" , Build.empty( Text.get( "schedules.no_lambdas" ) ) ) ];
		let [ waits , isOff ] = [ one?.waits ?? false , one?.is_off ?? false ];
		const rate = Object.assign( Build.input( String( one?.per_minute ?? 120 ) , "number" ) , { min: 1 , max: 6000 , required: true } );
		const size = Object.assign( Build.input( String( ( one?.size ?? 1_000_000 ) / 1000 ) , "number" ) , { min: 1 , max: 10_000 , required: true } );
		const holder = Build.make( "div" );
		holder.append( InstanceList.form( "" , Text.get( "editor.save" ) , async () => {
			const picked = chooser.value();
			await Called.sureOwn( [ { id: picked.account } ] );
			const saved = await Transport.send( "hooks.save" , { ...picked , name: name.value , is_new: !one , waits , is_off: isOff , per_minute: Number( rate.value ) , size: Number( size.value ) * 1000 } );
			await Granting.allowAsked( saved , picked );
			if ( one ) { Manage.leave( Text.get( "editor.saved" ) ); return; }
			const { address } = await Transport.send( "hooks.address" , { instance: saved.instance.id , name: saved.name } );
			holder.replaceChildren( this.shown( address ) );
		},
			Build.field( Text.get( "webhooks.name" ) , name , Text.get( "webhooks.name_help" ) ),
			...chooser.fields,
			chooser.can,
			Build.check( Text.get( "hooks.waits" ) , waits , ( isOn ) => { waits = isOn; } ),
			Build.check( Text.get( "hooks.off" ) , isOff , ( isOn ) => { isOff = isOn; } ),
			Build.more( Text.get( "schedules.more" ) , Build.field( Text.get( "hooks.per_minute" ) , rate ) , Build.field( Text.get( "hooks.size" ) , size ) ),
		));
		return [ heading , holder ];
	},
};
