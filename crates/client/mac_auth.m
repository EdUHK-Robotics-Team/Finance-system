// 从后台线程校验本机用户，系统处理 Touch ID 或密码，应用不接触解锁凭据。
#import <LocalAuthentication/LocalAuthentication.h>

int finance_authenticate(const char *reason) {
    @autoreleasepool {
        LAContext *context = [LAContext new];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block BOOL granted = NO;
        [context evaluatePolicy:LAPolicyDeviceOwnerAuthentication
                localizedReason:[NSString stringWithUTF8String:reason]
                          reply:^(BOOL success, NSError *error) {
                              granted = success && error == nil;
                              dispatch_semaphore_signal(done);
                          }];
        if (dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 120 * NSEC_PER_SEC))) {
            [context invalidate];
            return 0;
        }
        return granted ? 1 : 0;
    }
}
