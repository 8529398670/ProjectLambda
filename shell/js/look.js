// The Look screen: everyone's own choice of colors, and themes of their own.
const Look = {
	HEADING: "look.heading",
	// It belongs to a person and not to the settings of the host.
	isOwn: true,

	LONGEST_NAME: 80,

	COLORS: [ "accent" , "second" , "background" , "surface" ],

	async show() {
		// Another device may have changed it since.
		Themes.take( ( await Transport.send( "session.me" ) ).look );
		const all = Build.make( "div" , "shell-themes" );
		const buttons = Build.make( "div" , "shell-buttons mt-3 mb-0" );
		const draw = ( focused ) => {
			all.replaceChildren( ...Themes.all().map( ( theme ) => this.choice( theme , draw ) ) );
			buttons.replaceChildren( ...this.buttons( draw ) );
			if ( focused ) all.querySelector( "[aria-pressed=true]" )?.focus();
		};
		draw();
		return [ Build.card( "" , all , buttons ) ];
	},

	choice( theme , draw ) {
		const [ picture , name ] = [ Build.make( "span" , "shell-theme-picture" , Build.make( "span" , "" ) , Build.make( "span" , "" ) ) , Build.make( "span" , "" , Themes.name( theme ) ) ];
		picture.setAttribute( "aria-hidden" , "true" );
		Themes.draw( theme , picture );
		const button = Build.make( "button" , "shell-theme" , picture , name );
		button.type = "button";
		button.setAttribute( "aria-pressed" , String( theme.id === Themes.current.id ) );
		button.addEventListener( "click" , () => Screen.busy( button , async () => {
			try { await Themes.save( theme.id ); } finally { draw( true ); }
		} ) );
		return button;
	},

	buttons( draw ) {
		const { current , own } = Themes;
		const isOwn = own.some( ( { id } ) => id === current.id );
		const copy = () => ( { ...current , id: `own-${Transport.newId().slice( 0 , 8 )}` , name: Text.get( "look.copy_of" , { name: Themes.name( current ) } ).slice( 0 , this.LONGEST_NAME ) } );
		return [
			Build.button( Text.get( "look.make" ) , () => this.edit( copy() , true ) ),
			isOwn && Build.button( Text.get( "look.change" ) , () => this.edit( current ) ),
			isOwn && Build.button( Text.get( "look.delete" ) , async () => {
				await Themes.save( Themes.BUILT_IN[ 0 ].id , own.filter( ( { id } ) => id !== current.id ) );
				draw( true );
			} , "btn-outline-danger" ),
		].filter( Boolean );
	},

	// edit changes one theme. Every change is seen at once on a sample beside it, with the pairs
	// of colors that are too close to each other.
	edit( theme , isNew = false ) {
		return Manage.enter( async () => {
			const draft = { ...theme };
			const before = JSON.stringify( draft );
			const [ sample , problems ] = [ this.sample() , Build.make( "div" , "" ) ];
			problems.setAttribute( "role" , "status" );
			const save = Build.button( Text.get( "editor.save" ) , async () => {
				const others = Themes.own.filter( ( { id } ) => id !== draft.id );
				await Themes.save( draft.id , [ ...others , { ...draft , name: draft.name.trim() } ] );
				Manage.leave( Text.get( "editor.saved" ) );
			} , "btn-primary" );
			const look = () => {
				Themes.draw( draft , sample );
				const close = Themes.check( draft );
				const lines = close.map( ( { front , back , ratio , least } ) => Text.get( "look.too_close" , {
					front: Text.get( `look.color_${front}` ),
					back: Text.get( `look.color_${back}` ),
					ratio: ratio.toFixed( 1 ),
					least,
				} ) );
				problems.replaceChildren( lines.length > 0 ? Build.make( "div" , "alert alert-warning mt-3 mb-0" , ...lines.map( ( line ) => Build.line( line , "" ) ) ) : Build.line( Text.get( "look.fine" ) , "text-body-secondary mt-3" ) );
				save.disabled = lines.length > 0 || draft.name.trim() === "";
			};
			const name = Build.input( draft.name );
			name.maxLength = this.LONGEST_NAME;
			name.addEventListener( "input" , () => { draft.name = name.value; look(); } );
			const mode = Build.select( [ [ "light" , Text.get( "look.light" ) ] , [ "dark" , Text.get( "look.dark" ) ] ] , draft.mode );
			mode.addEventListener( "change" , () => {
				draft.mode = mode.value;
				// What was right on light cards is not on dark ones.
				for ( const color of [ "background" , "surface" ] ) {
					draft[ color ] = Themes.MODES[ draft.mode ][ color ];
					inputs[ color ].value = draft[ color ];
				}
				look();
			} );
			const inputs = Object.fromEntries( this.COLORS.map( ( color ) => {
				const input = Build.input( draft[ color ] ?? Themes.MODES[ draft.mode ][ color ] , "color" );
				input.classList.add( "form-control-color" );
				input.addEventListener( "input" , () => { draft[ color ] = input.value; look(); } );
				return [ color , input ];
			} ) );
			look();
			Manage.draft = { isChanged: () => JSON.stringify( draft ) !== before };
			return [ Text.get( isNew ? "look.make" : "look.change" ) , Build.card( "",
				Build.field( Text.get( "look.name" ) , name ),
				Build.field( Text.get( "look.mode" ) , mode ),
				Build.make( "div" , "shell-filter" , ...this.COLORS.map( ( color ) => Build.field( Text.get( `look.${color}` ) , inputs[ color ] ) ) ),
				sample,
				problems,
				Build.buttons( save ),
			) ];
		} );
	},

	// sample has one of everything that has a color.
	sample() {
		const part = ( look , text , tag = "span" ) => Build.make( tag , `shell-sample-${look}` , Text.get( text ) );
		const button = part( "button" , "look.sample_button" );
		const danger = part( "danger" , "look.sample_danger" );
		const card = Build.make( "div" , "shell-sample-card" , part( "text" , "look.sample_text" , "p" ) , part( "muted" , "look.sample_muted" , "p" ) , part( "link" , "look.sample_link" ) , part( "second" , "look.sample_second" ) , button , danger );
		const sample = Build.make( "div" , "shell-sample" , part( "bar" , "look.sample" , "div" ) , card );
		sample.setAttribute( "aria-hidden" , "true" );
		return sample;
	},
};
