// Whether everything on a screen fits, at the sizes of phones, a tablet and a computer, and
// whether everyone can use it.
import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { expect } from "./fixtures.js";

export const SIZES = {
	"a small phone": { width: 320 , height: 568 , touch: true },
	"a phone": { width: 390 , height: 664 , touch: true },
	"a phone on its side": { width: 750 , height: 342 , touch: true },
	"a tablet": { width: 768 , height: 1024 , touch: true },
	"a computer": { width: 1280 , height: 800 , touch: false },
};
export const LONG = "Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichen";

// What a page has that needs a rule of its own, each as a selector: other elements that have to
// fit, columns beside each other that scroll sideways, the part of one that scrolls up and down,
// and menus that open over what is below them. This one is for a page with none of them.
const NOTHING = { also: "x-none" , column: "x-none" , scrolls: "x-none" , menu: "x-none" };

// problemsIn runs inside a page and gives a line for everything that does not fit.
// With `large`, the text is twice its size, and only that is looked at.
function problemsIn( { touch , also , column , scrolls , menu , large = false } ) {
	const problems = [];
	const wide = document.documentElement.clientWidth;
	if ( document.documentElement.scrollWidth > wide ) problems.push( `it scrolls sideways, ${document.documentElement.scrollWidth} in ${wide}` );
	const dialog = [ ...document.querySelectorAll( "dialog[open]" ) ].at( -1 );
	for ( const element of ( dialog ?? document ).querySelectorAll( `a, button, summary, input, select, textarea, canvas, h1, h2, p, label, ${also}` ) ) {
		const box = element.getBoundingClientRect();
		if ( !element.checkVisibility() || !box.width ) continue;
		const name = `${element.tagName.toLowerCase()} ${element.id || element.className} "${( element.getAttribute( "aria-label" ) ?? element.textContent ).trim().slice( 0 , 30 )}"`;
		// The columns are beside each other and scroll, so there the column is the limit.
		const limit = element.closest( column )?.getBoundingClientRect() ?? { left: 0 , right: wide };
		if ( !element.closest( menu ) && ( box.left < limit.left - 0.5 || box.right > limit.right + 0.5 ) ) problems.push( `${name} sticks out, ${box.left} to ${box.right}` );
		// Text that gets larger while a menu is open can push its column out, and the menu with it.
		const [ least , most ] = large ? [ Math.min( 0 , limit.left ) , Math.max( wide , limit.right ) ] : [ 0 , wide ];
		if ( element.closest( menu ) && ( box.left < least || box.right > most ) ) problems.push( `${name} is outside the window, ${box.left} to ${box.right}` );
		// While what is in it is out of sight and not drawn, Safari still gives the width from before.
		const isDrawn = element.firstElementChild?.checkVisibility( { contentVisibilityAuto: true } ) ?? true;
		if ( isDrawn && !element.matches( "input, textarea, canvas" ) && element.scrollWidth > element.clientWidth + 1 && element.clientWidth ) problems.push( `${name} is cut off` );
		// A word with one letter in each line fits, but nobody can read it.
		const words = [ ...element.childNodes ].filter( ( { nodeType } ) => nodeType === Node.TEXT_NODE ).map( ( { data } ) => data.trim() ).join( "" );
		const letter = parseFloat( getComputedStyle( element ).fontSize );
		if ( isDrawn && words.length > 5 && box.width < 2 * letter && box.height > 5 * letter ) problems.push( `${name} is squeezed` );
		if ( !element.matches( "a, button, summary, input, select, textarea" ) ) continue;
		if ( large ) continue;
		if ( touch && element.matches( "input:not([type=checkbox]), select, textarea" ) && parseFloat( getComputedStyle( element ).fontSize ) < 16 ) problems.push( `${name} makes an iPhone zoom in` );
		const target = element.matches( "[type=checkbox], [type=radio]" ) ? element.parentElement.getBoundingClientRect() : box;
		// A link in the middle of a text is as high as its line.
		const isInText = element.matches( "a" ) && getComputedStyle( element ).display === "inline";
		if ( touch && !isInText && ( target.height < 43.5 || target.width < 43.5 ) ) problems.push( `${name} is too small for a finger, ${target.width} by ${target.height}` );
		const [ x , y ] = [ box.left + box.width / 2 , box.top + box.height / 2 ];
		const part = element.closest( scrolls )?.getBoundingClientRect() ?? { top: 0 , bottom: innerHeight };
		if ( x < 0 || x >= wide || y < Math.max( 0 , part.top ) || y >= Math.min( innerHeight , part.bottom ) ) continue;
		const top = document.elementFromPoint( x , y );
		// An open menu covers what is below it on purpose.
		if ( top && !element.contains( top ) && !top.contains( element ) && !top.closest( `${menu}, [popover]` ) ) problems.push( `${name} is covered by ${top.tagName.toLowerCase()} ${top.id || top.className}` );
	}
	return problems;
}

// movesIn gives what still moves when the device asks for less.
function movesIn() {
	const moves = [];
	for ( const element of document.querySelectorAll( "*" ) ) {
		const style = getComputedStyle( element );
		const long = [ ...style.transitionDuration.split( "," ) , ...style.animationName === "none" ? [] : style.animationDuration.split( "," ) ].some( ( time ) => parseFloat( time ) > 0.01 );
		if ( long && element.checkVisibility() ) moves.push( `${element.tagName.toLowerCase()} ${element.id || element.className} moves` );
	}
	return moves;
}

// ringsIn gives what does not show that it has the focus, or is cut off so that this cannot be seen
// all around it.
function ringsIn() {
	const problems = [];
	const within = [ ...document.querySelectorAll( "dialog[open]" ) ].at( -1 ) ?? document;
	// A menu closes when the focus goes elsewhere.
	if ( document.querySelector( "[role=menu]:not([hidden])" )?.checkVisibility() ) return problems;
	const before = document.activeElement;
	for ( const element of within.querySelectorAll( "a[href], button, summary, input, select, textarea, [tabindex='0']" ) ) {
		if ( element.disabled || element.tabIndex < 0 || !element.checkVisibility() ) continue;
		element.focus( { focusVisible: true , preventScroll: true } );
		if ( document.activeElement !== element ) continue;
		const name = `${element.tagName.toLowerCase()} ${element.id || element.className} "${( element.getAttribute( "aria-label" ) ?? element.textContent ).trim().slice( 0 , 30 )}"`;
		const style = getComputedStyle( element );
		const hasOutline = style.outlineStyle !== "none" && parseFloat( style.outlineWidth ) > 0;
		if ( !hasOutline && style.boxShadow === "none" ) problems.push( `${name} does not show the focus` );
		if ( !hasOutline ) continue;
		// So much of it has to be there on each side. The rest can be under an edge.
		const grows = parseFloat( style.outlineOffset ) + 1.5;
		const box = element.getBoundingClientRect();
		for ( let around = element.parentElement; around; around = around.parentElement ) {
			const { overflowX , overflowY , contentVisibility , display } = getComputedStyle( around );
			if ( display === "contents" || overflowX === "visible" && overflowY === "visible" && contentVisibility !== "auto" ) continue;
			const edge = around.getBoundingClientRect();
			const [ left , top ] = [ edge.left + around.clientLeft - around.scrollLeft , edge.top + around.clientTop - around.scrollTop ];
			const [ right , bottom ] = [ left + around.scrollWidth , top + around.scrollHeight ];
			if ( box.left - grows < left - 0.5 || box.top - grows < top - 0.5 || box.right + grows > right + 0.5 || box.bottom + grows > bottom + 0.5 ) {
				problems.push( `${name} has its ring cut off by ${around.tagName.toLowerCase()} ${around.id || around.className}` );
				break;
			}
			// It scrolls until all of it is there, so what is around that cuts off nothing.
			if ( around.scrollHeight > around.clientHeight + 1 && overflowY !== "hidden" ) break;
		}
	}
	if ( before?.isConnected ) before.focus( { preventScroll: true } ); else document.activeElement?.blur();
	return problems;
}

const axe = readFile( createRequire( import.meta.url ).resolve( "axe-core/axe.min.js" ) , "utf8" );

// barriersIn runs axe-core in a frame, and gives a line for each thing it finds. The rules are
// those of WCAG 2.2, level AA. In each other theme only the colors can differ.
export async function barriersIn( frame , onlyColors = false ) {
	if ( !await frame.evaluate( () => typeof window.axe === "object" ) ) await frame.evaluate( await axe );
	return frame.evaluate( async ( onlyColors ) => {
		const runOnly = onlyColors ? { type: "rule" , values: [ "color-contrast" ] } : { type: "tag" , values: [ "wcag2a" , "wcag2aa" , "wcag21a" , "wcag21aa" , "wcag22aa" ] };
		// The sample of a theme shows colors that are not right yet.
		const context = { include: [ document ] , exclude: [ ...document.querySelectorAll( ".shell-sample" ) ] };
		const { violations } = await window.axe.run( context , { runOnly , iframes: false , resultTypes: [ "violations" ] } );
		return violations.flatMap( ( { id , nodes } ) => nodes.map( ( { target , failureSummary } ) => `${id}: ${target.join( " " )}: ${failureSummary.replaceAll( "\n" , " " )}` ) );
	} , onlyColors );
}

// inEveryTheme does something in each built-in theme of the shell and of the page in its frame.
export async function inEveryTheme( page , work ) {
	const put = ( id ) => page.evaluate( ( id ) => Themes.use( Themes.find( id ) ) , id );
	const [ usual , ...others ] = await page.evaluate( () => [ Themes.current.id , ...Themes.BUILT_IN.map( ( { id } ) => id ).filter( ( id ) => id !== Themes.current.id ) ] );
	for ( const id of others ) {
		await put( id );
		// A page draws its theme once it has heard of it.
		await page.waitForTimeout( 50 );
		await work( id );
	}
	await put( usual );
}

// checkOf looks at the shell and at the page in its frame, and leaves a picture of both.
export const checkOf = ( page , info , touch , special = {} ) => async ( screen ) => {
	await page.screenshot( { path: info.outputPath( `${screen}.png` ) } );
	const each = async ( what , look ) => {
		for ( const frame of page.frames() ) expect.soft( await look( frame ) , `${screen}, ${frame === page.mainFrame() ? "the shell" : "the page"}${what}` ).toEqual( [] );
	};
	const fits = ( more ) => ( frame ) => frame.evaluate( problemsIn , { ...NOTHING , ...special , ...more , touch } );
	await each( "" , fits() );
	const { width } = page.viewportSize();
	// Between the smallest and the largest one nothing here can differ.
	if ( width !== SIZES[ "a small phone" ].width && width !== SIZES[ "a computer" ].width ) return;
	// A color that is still on its way to another one is none of the theme's.
	await page.emulateMedia( { reducedMotion: "reduce" } );
	await each( ", with less movement" , ( frame ) => frame.evaluate( movesIn ) );
	await each( ", for everyone" , ( frame ) => barriersIn( frame ) );
	if ( !touch ) {
		// Only after a key does a browser show it for everything.
		await page.keyboard.press( "Shift" );
		await each( ", with the focus" , ( frame ) => frame.evaluate( ringsIn ) );
	}
	// The colors are the same at every size.
	if ( !touch ) await inEveryTheme( page , ( theme ) => each( `, colors of ${theme}` , ( frame ) => barriersIn( frame , true ) ) );
	await page.emulateMedia( { reducedMotion: null } );
	const size = ( size ) => Promise.all( page.frames().map( ( frame ) => frame.evaluate( ( size ) => { document.documentElement.style.fontSize = size; return new Promise( ( resolve ) => { requestAnimationFrame( () => requestAnimationFrame( () => resolve() ) ); } ); } , size ) ) );
	await size( "200%" );
	await each( ", at twice the text" , fits( { large: true } ) );
	await size( "" );
};
