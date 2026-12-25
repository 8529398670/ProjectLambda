// randomly gives numbers that are the same each time.
export function randomly( seed ) {
	return ( below ) => {
		seed = Math.imul( seed , 1_103_515_245 ) + 12_345 >>> 0;
		return ( seed >>> 8 ) % below;
	};
}
