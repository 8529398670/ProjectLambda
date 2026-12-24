// A config.yaml as a form and as text. There is only the text: a change in the form goes
// into it at the host, which keeps the comments and says what is wrong.
class Editor {
	// `look` asks the host about { text , changes }, `form` gives the fields for an editor, and
	// `save` takes the text and gives the problems.
	constructor( { text , look , form , save } ) {
		// `pending` is what was changed in the form and is not in the text yet. It stays there
		// until the host has read it, so that a change cannot get lost on the way.
		Object.assign( this , { text , look , form , save , fields: {} , turn: Promise.resolve() , pending: [] , base: text } );
		// Whoever starts with nothing knows that things are missing.
		this.isQuiet = text === "";
		this.isForm = true;
		this.formTab = Build.button( Text.get( "editor.form" ) , () => this.choose( true ) );
		this.textTab = Build.button( Text.get( "editor.text" ) , () => this.choose( false ) );
		this.place = Build.make( "div" , "shell-form" );
		this.said = Build.make( "div" );
		this.said.setAttribute( "aria-live" , "polite" );
		this.area = Build.area( text , 18 );
		this.area.setAttribute( "aria-label" , Text.get( "editor.text" ) );
		this.area.addEventListener( "change" , () => this.take().catch( ( error ) => Screen.explain( error ) ) );
	}

	// open gives what to show, once the host has read the text.
	async open() {
		await this.take();
		// What the host made of the text is where changes are counted from.
		this.base = this.text;
		Manage.draft = this;
		this.show();
		const save = Build.button( Text.get( "editor.save" ) , () => this.finish() , "btn-primary" );
		return Build.card( "" , Build.make( "div" , "shell-buttons" , this.formTab , this.textTab ) , this.place , this.said , Build.buttons( save ) );
	}

	show() {
		for ( const [ tab , isIt ] of [ [ this.formTab , this.isForm ] , [ this.textTab , !this.isForm ] ] ) {
			tab.setAttribute( "aria-pressed" , String( isIt ) );
			tab.classList.toggle( "active" , isIt );
		}
		this.place.replaceChildren( ...this.isForm ? this.form( this ) : [ this.area ] );
	}

	async choose( isForm ) {
		await this.take();
		// A text that nobody can read has no fields.
		this.isForm = isForm && this.fields !== null;
		this.show();
	}

	// take reads the text again, with the changes of the form in it. They go one after the
	// other. If the host cannot be asked, they stay and go the next time.
	take() {
		const turn = this.turn.then( async () => {
			for ( ;; ) {
				const before = this.isForm ? this.text : this.area.value;
				const sent = this.pending.length;
				const { text , fields , problems , warnings } = await this.look( { text: before , changes: this.pending.slice( 0 , sent ) } );
				// Something was typed while the host read it, and that is not to be lost.
				if ( !this.isForm && this.area.value !== before ) continue;
				this.pending.splice( 0 , sent );
				this.text = this.area.value = text;
				this.fields = fields ?? ( text.trim() === "" ? {} : null );
				const shown = this.isQuiet ? [] : problems;
				this.said.replaceChildren( ...shown.length > 0 ? [ Build.problems( shown , "alert-danger" ) ] : [] , ...warnings.length > 0 ? [ Build.problems( warnings , "alert-warning" ) ] : [] );
				// A change that did not go in must not look as if it had.
				if ( sent > 0 && text === before ) this.show();
				return;
			}
		} );
		this.turn = turn.catch( () => {} );
		return turn;
	}

	set( path , value ) {
		this.pending.push( { path , value } );
		return this.take().catch( ( error ) => Screen.explain( error ) );
	}

	async finish() {
		// What did not reach the host before goes now, and if it cannot, nothing is saved.
		await this.take();
		let problems;
		try {
			problems = await this.save( this.text );
		} catch ( error ) {
			if ( error.code !== "changed" ) throw error;
			// Another tab or device saved these settings first.
			throw new HostError( 412 , { code: "settings_changed" , message: Text.get( "errors.settings_changed" ) , source: "browser" } );
		}
		if ( problems.length === 0 ) return Manage.leave( Text.get( "editor.saved" ) );
		this.isQuiet = false;
		this.said.replaceChildren( Build.problems( problems , "alert-danger" ) );
	}

	// isChanged says whether there is something that is not saved.
	isChanged() {
		return this.pending.length > 0 || ( this.isForm ? this.text : this.area.value ) !== this.base;
	}

	// shown is what the form has: the text, with the changes that the host has not read yet.
	shown() {
		if ( this.pending.length === 0 ) return this.fields;
		const fields = structuredClone( this.fields ?? {} );
		for ( const { path , value } of this.pending ) {
			let part = fields;
			for ( const key of path.slice( 0 , -1 ) ) part = Fields.isObject( part[ key ] ) ? part[ key ] : part[ key ] = {};
			if ( value === null ) delete part[ path.at( -1 ) ]; else part[ path.at( -1 ) ] = value;
		}
		return fields;
	}

	// value gives what the text has at a path.
	value( path ) {
		return path.reduce( ( part , key ) => Fields.isObject( part ) && Object.hasOwn( part , key ) ? part[ key ] : undefined , this.shown() );
	}

	// The fields of a form.

	line( label , path , help ) {
		const input = Build.input( String( this.value( path ) ?? "" ) );
		input.addEventListener( "change" , () => this.set( path , input.value.trim() || null ) );
		return Build.field( label , input , help );
	}

	choice( label , path , options , usual , help ) {
		const select = Build.select( options , String( this.value( path ) ?? usual ) );
		select.addEventListener( "change" , () => this.set( path , select.value ) );
		return Build.field( label , select , help );
	}

	toggle( label , path , usual ) {
		return Build.check( label , String( this.value( path ) ?? usual ) === "true" , ( isOn ) => this.set( path , isOn ) );
	}

	listAt( path ) {
		const list = this.value( path );
		return Array.isArray( list ) ? list.map( String ) : [];
	}

	// lines is a list with one entry on each line.
	lines( label , path , help ) {
		const area = Build.area( this.listAt( path ).join( "\n" ) , 3 );
		area.addEventListener( "change" , () => {
			const list = area.value.split( "\n" ).map( ( line ) => line.trim() ).filter( Boolean );
			this.set( path , list.length > 0 ? list : null );
		} );
		return Build.field( label , area , help );
	}

	// some is a list of what can be chosen, as [ value , text ].
	some( label , path , options ) {
		const list = this.listAt( path );
		const all = [ ...options , ...list.filter( ( one ) => !options.some( ( [ value ] ) => value === one ) ).map( ( one ) => [ one , one ] ) ];
		const checks = all.map( ( [ value , text ] ) => Build.check( text , list.includes( value ) , ( isOn ) => {
			const now = this.listAt( path ).filter( ( one ) => one !== value );
			if ( isOn ) now.push( value );
			this.set( path , now.length > 0 ? now : null );
		} ) );
		return Build.make( "fieldset" , "mb-3" , Build.make( "legend" , "form-label" , label ) , ...checks );
	}
}
