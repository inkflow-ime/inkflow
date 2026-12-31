const job = {native:{
    path: name => __inkflow.invoke(name, "$path"),
    exec: (name, options = {}) => __inkflow.invoke(name, "$exec", options.args || [], options.stdin),
    open: async name => {
        await __inkflow.invoke(name, "$open")
        return {
            call: (method, params, bytes) => __inkflow.invoke(name, method, params, bytes),
            close: () => __inkflow.invoke(name, "$close")
        }
    }
}}
