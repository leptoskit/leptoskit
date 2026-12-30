// A scriptable stand-in for the slice of `@kit.AbilityKit` the plugin uses.
export interface Configuration {
	fontSizeScale?: number;
	fontWeightScale?: number;
}

interface EnvironmentCallback {
	onConfigurationUpdated(configuration: Configuration): void;
	onMemoryLevel(level: number): void;
}

/** The simulated app's environment. Tests call `change`. */
export const environment = {
	callbacks: new Map<number, EnvironmentCallback>(),
	next: 0,
	change(configuration: Configuration): void {
		this.callbacks.forEach((callback) =>
			callback.onConfigurationUpdated(configuration)
		);
	},
};

// deno-lint-ignore no-namespace
export namespace common {
	export interface Context {
		readonly applicationInfo: { name: string };
	}
	export interface UIAbilityContext extends Context {
		readonly config: Configuration;
		getApplicationContext(): {
			on(type: "environment", callback: EnvironmentCallback): number;
			off(type: "environment", id: number): Promise<void>;
		};
	}
}

/** A context whose ability started with `config`. */
export function ability(config: Configuration): common.UIAbilityContext {
	return {
		applicationInfo: { name: "dev.leptoskit.test" },
		config: config,
		getApplicationContext: () => ({
			on: (_type, callback) => {
				environment.callbacks.set(environment.next, callback);
				return environment.next++;
			},
			off: (_type, id) => {
				environment.callbacks.delete(id);
				return Promise.resolve();
			},
		}),
	};
}
