// The parts that the settings screens are made of. Every text goes in as text, never as
// HTML.
const Build = {
	// make makes an element. `inside` has texts and other elements, and what is null or
	// false is left out.
	make( tag , look = "" , ...inside ) {
		const element = document.createElement( tag );
		if ( look ) element.className = look;
		element.append( ...inside.filter( ( part ) => part !== null && part !== undefined && part !== false ) );
		return element;
	},

	line( text , look = "small text-body-secondary" ) {
		return this.make( "p" , `mb-0 ${look}` , text );
	},

	icon( name ) {
		const icon = this.make( "i" , `bi bi-${name}` );
		icon.setAttribute( "aria-hidden" , "true" );
		return icon;
	},

	card( heading , ...inside ) {
		return this.make( "div" , "card" , this.make( "div" , "card-body" , heading && this.make( "h2" , "h5" , heading ) , ...inside ) );
	},

	buttons( ...buttons ) {
		return this.make( "div" , "shell-buttons mt-3 mb-0" , ...buttons );
	},

	// button runs its work once at a time and shows what went wrong.
	button( text , work , look = "btn-outline-secondary" ) {
		const button = this.make( "button" , `btn ${look}` , text );
		button.type = "button";
		button.addEventListener( "click" , () => Screen.busy( button , work ) );
		return button;
	},

	// row is one thing of a list. With `open`, all of it is a button that leads into it.
	row( { icon , name , details = [] , problem , open , buttons = [] } ) {
		const words = this.make( "span" , "shell-row-words" , this.make( "strong" , "" , name ) );
		for ( const detail of details.filter( Boolean ) ) words.append( this.make( "span" , "small text-body-secondary" , detail ) );
		if ( problem ) words.append( this.make( "span" , "small text-danger" , problem ) );
		const inside = [ icon && this.icon( icon ) , words ];
		if ( !open ) return this.make( "div" , "shell-row" , ...inside , buttons.some( Boolean ) && this.make( "div" , "shell-row-buttons" , ...buttons ) );
		const row = this.make( "button" , "shell-row" , ...inside , this.icon( "chevron-right" ) );
		row.type = "button";
		row.addEventListener( "click" , () => Screen.busy( row , open ) );
		return row;
	},

	// rows is a list of them, or what to say if there are none.
	rows( rows , empty ) {
		return rows.length > 0 ? this.make( "div" , "shell-rows" , ...rows ) : this.empty( empty );
	},

	// field puts a label and a help around something to fill in.
	field( label , control , help ) {
		const about = help && this.make( "div" , "form-text" , help );
		if ( about ) about.dataset.help = "";
		return this.make( "host-field" , "" , this.make( "label" , "form-label" , label ) , control , about );
	},

	// tabs has the names of the tabs and what each shows. `changed` hears the number of the one
	// that was chosen.
	tabs( label , names , at , changed , ...panels ) {
		const tabs = this.make( "host-tabs" , "" , this.make( "div" , "" , ...names.map( ( name ) => this.make( "button" , "" , name ) ) ) , ...panels );
		tabs.setAttribute( "aria-label" , label );
		tabs.at = at;
		tabs.addEventListener( "change" , ( { target , detail } ) => { if ( target === tabs ) changed( detail ); } );
		return tabs;
	},

	// empty is what a list says that has nothing in it.
	empty( text ) {
		const said = this.make( "p" , "mb-0 text-body-secondary" , text );
		said.dataset.state = "empty";
		const state = this.make( "host-state" , "" , said );
		state.state = "empty";
		return state;
	},

	input( value = "" , type = "text" ) {
		const input = this.make( "input" , "form-control" );
		Object.assign( input , { type , value , autocomplete: "off" , spellcheck: false } );
		input.setAttribute( "autocapitalize" , "none" );
		return input;
	},

	area( value , rows ) {
		const area = this.make( "textarea" , "form-control shell-code" );
		Object.assign( area , { value , rows , spellcheck: false } );
		area.setAttribute( "autocapitalize" , "none" );
		return area;
	},

	// select takes its options as [ value , text ]. A value that is not among them is added,
	// so that nothing is changed only by looking at it.
	select( options , value = "" ) {
		const all = options.some( ( [ one ] ) => one === value ) ? options : [ [ value , value ] , ...options ];
		const select = this.make( "select" , "form-select" , ...all.map( ( [ one , text ] ) => new Option( text , one ) ) );
		select.value = value;
		return select;
	},

	check( label , isChecked , changed ) {
		const input = this.make( "input" , "form-check-input" );
		Object.assign( input , { type: "checkbox" , checked: isChecked , id: "field-" + Transport.newId() } );
		input.addEventListener( "change" , () => changed( input.checked ) );
		const name = this.make( "label" , "form-check-label" , label );
		name.htmlFor = input.id;
		return this.make( "div" , "form-check shell-check" , input , name );
	},

	// code shows a text as it is.
	code( text ) {
		const code = this.make( "pre" , "shell-log" , text );
		code.tabIndex = 0;
		return code;
	},

	// more is something that opens with a press.
	more( name , ...inside ) {
		return this.make( "details" , "shell-more" , this.make( "summary" , "" , name ) , ...inside );
	},

	bytes( count ) {
		const units = [ "byte" , "kilobyte" , "megabyte" , "gigabyte" , "terabyte" ];
		const step = Math.min( units.length - 1 , Math.floor( Math.log10( Math.max( 1 , count ) ) / 3 ) );
		const options = { style: "unit" , unit: units[ step ] , unitDisplay: step > 0 ? "short" : "long" , maximumFractionDigits: 1 };
		return new Intl.NumberFormat( [] , options ).format( count / 1000 ** step );
	},

	time( time ) {
		return new Date( time ).toLocaleString( [] , { dateStyle: "medium" , timeStyle: "short" } );
	},

	milliseconds( count ) {
		const isShort = count < 1000;
		const options = { style: "unit" , unit: isShort ? "millisecond" : "second" , maximumFractionDigits: 1 };
		return new Intl.NumberFormat( [] , options ).format( isShort ? count : count / 1000 );
	},

	// sentence makes one of what the host says in the middle of its own.
	sentence( text ) {
		return text && text[ 0 ].toUpperCase() + text.slice( 1 ) + ( /[.!?]$/.test( text ) ? "" : "." );
	},

	// problems lists what is wrong in a file, with the lines.
	problems( problems , look ) {
		const lines = problems.map( ( { line , message } ) => this.line( line > 0 ? Text.get( "editor.line" , { line , message } ) : this.sentence( message ) , "" ) );
		return this.make( "div" , `alert ${look} mt-3 mb-0` , ...lines );
	},
};
